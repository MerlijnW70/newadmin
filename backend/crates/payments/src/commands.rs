use commands::{Command, CommandCtx, DomainEvent, SubjectType, after_state, topics};
use db::DbError;
use kernel::Code;
use kernel::{AppError, AppResult, Permission};
use numbering::Date;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::lock::lock_invoices;
use crate::model::{PAYMENT_COLUMNS, Payment, PaymentRow};
use crate::query::{payable_target, today};
use crate::validate::{validate_payment, validate_reason};

pub const NOT_PAYABLE_DOCUMENT: Code = Code::new("not_payable_document");
pub const PAYMENT_VOIDED: Code = Code::new("payment_voided");
pub const PAYMENT_LINKED: Code = Code::new("payment_linked");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RecordPayment {
    pub document_id: Uuid,
    pub amount: String,
    #[schema(format = Date)]
    pub paid_on: String,
    pub method: String,
    pub reference: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct VoidPayment {
    pub id: Uuid,
    pub reason: String,
}

pub fn not_payable_document() -> AppError {
    AppError::Conflict {
        code: NOT_PAYABLE_DOCUMENT,
        message: "Payments can only be recorded on issued or imported invoices".into(),
    }
}

pub fn payment_voided() -> AppError {
    AppError::Conflict {
        code: PAYMENT_VOIDED,
        message: "The payment is already voided".into(),
    }
}

pub fn payment_linked() -> AppError {
    AppError::Conflict {
        code: PAYMENT_LINKED,
        message: "The payment comes from a bank transaction; unmatch the bank transaction instead"
            .into(),
    }
}

pub fn format_date((year, month, day): Date) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

pub fn amount_cents(amount: &str) -> Option<i64> {
    let mut value: Decimal = amount.parse().ok()?;
    value.rescale(2);
    i64::try_from(value.mantissa()).ok()
}

fn payment_event(topic: &'static str, payment: &Payment, payload: Value) -> Vec<DomainEvent> {
    vec![DomainEvent {
        topic,
        subject: Some((SubjectType::Payment, payment.id)),
        payload,
    }]
}

async fn refusal(conn: &mut PgConnection, id: Uuid) -> AppError {
    let known = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM payments WHERE id = $1)")
        .bind(id)
        .fetch_one(conn)
        .await;
    match known {
        Ok(true) => payment_voided(),
        Ok(false) => AppError::NotFound,
        Err(error) => DbError::from(error).into(),
    }
}

async fn linked(conn: &mut PgConnection, id: Uuid) -> AppResult<bool> {
    let found = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM bank_matches m JOIN bank_transactions t \
         ON t.id = m.transaction_id WHERE m.payment_id = $1 AND t.status = 'matched')",
    )
    .bind(id)
    .fetch_one(conn)
    .await
    .map_err(DbError::from)?;
    Ok(found)
}

impl Command for RecordPayment {
    const NAME: &'static str = "payments.record";
    const PERMISSION: Permission = Permission::InvoicesIssue;
    type Output = Payment;

    fn audit_output(output: &Payment) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Payment) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Payment, output.id))
    }

    fn events(output: &Payment) -> Vec<DomainEvent> {
        let payload = json!({
            "payment_id": output.id,
            "document_id": output.document_id,
            "amount_cents": amount_cents(&output.amount),
        });
        payment_event(topics::PAYMENT_RECORDED, output, payload)
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Payment> {
        let tenant = ctx.tenant();
        let user = ctx.actor().user_id;
        let conn = ctx.conn();
        let today = today(&mut *conn).await?;
        let valid = validate_payment(
            &self.amount,
            &self.paid_on,
            &self.method,
            self.reference.as_deref(),
            self.note.as_deref(),
            today,
        )?;
        lock_invoices(&mut *conn, &[self.document_id]).await?;
        if !payable_target(&mut *conn, self.document_id).await? {
            return Err(not_payable_document());
        }
        let sql = format!(
            "INSERT INTO payments (organization_id, document_id, amount, paid_on, method, \
             reference, note, created_by) VALUES ($1, $2, $3, $4::date, $5, $6, $7, $8) \
             RETURNING {PAYMENT_COLUMNS}"
        );
        let row: PaymentRow = sqlx::query_as(&sql)
            .bind(tenant.as_uuid())
            .bind(self.document_id)
            .bind(Decimal::new(valid.cents, 2))
            .bind(format_date(valid.paid_on))
            .bind(valid.method)
            .bind(valid.reference)
            .bind(valid.note)
            .bind(user.as_uuid())
            .fetch_one(conn)
            .await
            .map_err(DbError::from)?;
        Ok(row.view())
    }
}

impl Command for VoidPayment {
    const NAME: &'static str = "payments.void";
    const PERMISSION: Permission = Permission::InvoicesIssue;
    type Output = Payment;

    fn audit_output(output: &Payment) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Payment) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Payment, output.id))
    }

    fn events(output: &Payment) -> Vec<DomainEvent> {
        let payload = json!({ "payment_id": output.id, "document_id": output.document_id });
        payment_event(topics::PAYMENT_VOIDED, output, payload)
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Payment> {
        let reason = validate_reason(&self.reason)?;
        let user = ctx.actor().user_id;
        let conn = ctx.conn();
        if linked(&mut *conn, self.id).await? {
            return Err(payment_linked());
        }
        let sql = format!(
            "UPDATE payments SET voided_at = now(), voided_by = $2, void_reason = $3 \
             WHERE id = $1 AND voided_at IS NULL RETURNING {PAYMENT_COLUMNS}"
        );
        let row: Option<PaymentRow> = sqlx::query_as(&sql)
            .bind(self.id)
            .bind(user.as_uuid())
            .bind(reason)
            .fetch_optional(&mut *conn)
            .await
            .map_err(DbError::from)?;
        match row {
            Some(row) => Ok(row.view()),
            None => Err(refusal(conn, self.id).await),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_become_whole_cents() {
        let cases = [
            ("12.50", Some(1250)),
            ("0.01", Some(1)),
            ("-3.05", Some(-305)),
            ("7", Some(700)),
            ("1.5", Some(150)),
            ("99999999999.99", Some(9_999_999_999_999)),
            ("100000000000000000000", None),
            ("", None),
            ("twelve", None),
        ];
        for (amount, cents) in cases {
            assert_eq!(amount_cents(amount), cents, "{amount}");
        }
    }
}
