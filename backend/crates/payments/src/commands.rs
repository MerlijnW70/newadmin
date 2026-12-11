use commands::{Command, CommandCtx, SubjectType, after_state};
use db::DbError;
use kernel::{AppError, AppResult, Permission};
use numbering::Date;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::model::{PAYMENT_COLUMNS, Payment, PaymentRow};
use crate::query::{payable_target, today};
use crate::validate::{validate_payment, validate_reason};

pub const NOT_PAYABLE_DOCUMENT: &str = "not_payable_document";
pub const PAYMENT_VOIDED: &str = "payment_voided";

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

pub fn format_date((year, month, day): Date) -> String {
    format!("{year:04}-{month:02}-{day:02}")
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

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Payment> {
        let reason = validate_reason(&self.reason)?;
        let user = ctx.actor().user_id;
        let conn = ctx.conn();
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
