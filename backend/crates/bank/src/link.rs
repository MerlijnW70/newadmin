use std::collections::{HashMap, HashSet};

use commands::{Command, CommandCtx, SubjectType, after_state};
use db::DbError;
use kernel::Code;
use kernel::{AppError, AppResult, FieldError, Permission};
use payments::commands::payment_voided;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::matching::MAX_ALLOCATIONS;
use crate::model::{ALLOCATION_MISMATCH, BankTransaction, UNMATCHED, transaction_not_open};
use crate::query::{decimal_cents, transaction_row, transaction_view};

pub const PAYMENT_IDS: &str = "payment_ids";
pub const PAYMENT_ALREADY_LINKED: Code = Code::new("payment_already_linked");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LinkBankTransaction {
    pub transaction_id: Uuid,
    pub payment_ids: Vec<Uuid>,
}

pub fn payment_mismatch() -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: PAYMENT_IDS.into(),
            code: ALLOCATION_MISMATCH,
            detail: None,
            message: "Give 1 to 20 distinct payments with the sign of the transaction that add \
                      up to its amount"
                .into(),
        }],
    }
}

pub fn payment_already_linked() -> AppError {
    AppError::Conflict {
        code: PAYMENT_ALREADY_LINKED,
        message: "The payment is already linked to a bank transaction".into(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
struct PaymentRow {
    id: Uuid,
    amount: Decimal,
    voided: bool,
    linked: bool,
}

fn distinct(ids: &[Uuid]) -> AppResult<()> {
    let unique: HashSet<&Uuid> = ids.iter().collect();
    if (1..=MAX_ALLOCATIONS).contains(&ids.len()) && unique.len() == ids.len() {
        Ok(())
    } else {
        Err(payment_mismatch())
    }
}

async fn locked_payments(
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> AppResult<HashMap<Uuid, PaymentRow>> {
    let rows: Vec<PaymentRow> = sqlx::query_as(
        "SELECT p.id, p.amount, p.voided_at IS NOT NULL AS voided, \
         EXISTS (SELECT 1 FROM bank_matches m WHERE m.payment_id = p.id) AS linked \
         FROM payments p WHERE p.id = ANY($1) ORDER BY p.id FOR UPDATE OF p",
    )
    .bind(ids)
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    Ok(rows.into_iter().map(|row| (row.id, row)).collect())
}

fn allocate(amount: i64, ids: &[Uuid], rows: &HashMap<Uuid, PaymentRow>) -> AppResult<()> {
    let mut total = 0;
    for id in ids {
        let row = rows.get(id).ok_or(AppError::NotFound)?;
        if row.voided {
            return Err(payment_voided());
        }
        if row.linked {
            return Err(payment_already_linked());
        }
        let cents = decimal_cents(row.amount)?;
        if cents.signum() != amount.signum() {
            return Err(payment_mismatch());
        }
        total += cents;
    }
    if total == amount {
        Ok(())
    } else {
        Err(payment_mismatch())
    }
}

impl Command for LinkBankTransaction {
    const NAME: &'static str = "bank.match_transaction";
    const PERMISSION: Permission = Permission::InvoicesIssue;
    type Output = BankTransaction;

    fn audit_output(output: &BankTransaction) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &BankTransaction) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::BankTransaction, output.id))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<BankTransaction> {
        let tenant = ctx.tenant().as_uuid();
        let user = ctx.actor().user_id.as_uuid();
        let conn = ctx.conn();
        let row = transaction_row(&mut *conn, self.transaction_id, true).await?;
        if row.status != UNMATCHED {
            return Err(transaction_not_open());
        }
        distinct(&self.payment_ids)?;
        let payments = locked_payments(&mut *conn, &self.payment_ids).await?;
        allocate(row.cents()?, &self.payment_ids, &payments)?;
        sqlx::query(
            "UPDATE bank_transactions SET status = 'matched', decided_by = $2, \
             decided_at = now() WHERE id = $1",
        )
        .bind(row.id)
        .bind(user)
        .execute(&mut *conn)
        .await
        .map_err(DbError::from)?;
        for payment in &self.payment_ids {
            sqlx::query(
                "INSERT INTO bank_matches (transaction_id, payment_id, organization_id) \
                 VALUES ($1, $2, $3)",
            )
            .bind(row.id)
            .bind(payment)
            .bind(tenant)
            .execute(&mut *conn)
            .await
            .map_err(DbError::from)?;
        }
        transaction_view(conn, row.id).await
    }
}
