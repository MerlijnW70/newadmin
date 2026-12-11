use commands::{Batch, Command, CommandCtx, PERMISSION_DENIED, SubjectType, after_state};
use db::{Db, DbError};
use kernel::{Actor, AppError, AppResult, MembershipRole, Permission, TenantId, role_allows};
use payments::validate::{parse_cents, validate_reason};
use payments::{RecordPayment, VoidPayment};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::matcher::{auto_matchable, suggest};
use crate::model::{
    Allocation, AutoMatchResult, BankTransaction, IGNORED, MATCHED, MatchRule, MatchTransaction,
    SkippedTransaction, UNMATCHED, UnmatchTransaction, allocation_mismatch, plain,
    transaction_not_open,
};
use crate::query::{
    TRANSACTION_COLUMNS, TransactionRow, open_items, transaction_row, transaction_view,
};

pub const MAX_ALLOCATIONS: usize = 20;
pub const BANK_TRANSFER: &str = "bank_transfer";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LinkBankTransaction {
    pub transaction_id: Uuid,
    pub payment_ids: Vec<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct IgnoreTransaction {
    pub transaction_id: Uuid,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ReopenTransaction {
    pub transaction_id: Uuid,
}

fn denied() -> AppError {
    AppError::Denied {
        code: PERMISSION_DENIED,
    }
}

async fn refusal(conn: &mut PgConnection, id: Uuid) -> AppError {
    match transaction_row(conn, id, false).await {
        Ok(_) => transaction_not_open(),
        Err(error) => error,
    }
}

async fn decide(
    conn: &mut PgConnection,
    sql: &str,
    binds: (Uuid, Option<Uuid>, Option<String>),
) -> AppResult<Option<Uuid>> {
    let (id, user, reason) = binds;
    let found = sqlx::query_scalar(sql)
        .bind(id)
        .bind(user)
        .bind(reason)
        .fetch_optional(conn)
        .await
        .map_err(DbError::from)?;
    Ok(found)
}

async fn decided(
    conn: &mut PgConnection,
    id: Option<Uuid>,
    asked: Uuid,
) -> AppResult<BankTransaction> {
    match id {
        Some(id) => transaction_view(conn, id).await,
        None => Err(refusal(conn, asked).await),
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
        let sql = "UPDATE bank_transactions SET status = 'matched', decided_by = $2, \
                   decided_at = now(), ignore_reason = $3 \
                   WHERE id = $1 AND status = 'unmatched' RETURNING id";
        let decided = decide(&mut *conn, sql, (self.transaction_id, Some(user), None)).await?;
        let Some(id) = decided else {
            return Err(refusal(conn, self.transaction_id).await);
        };
        for payment in &self.payment_ids {
            sqlx::query(
                "INSERT INTO bank_matches (transaction_id, payment_id, organization_id) \
                 VALUES ($1, $2, $3)",
            )
            .bind(id)
            .bind(payment)
            .bind(tenant)
            .execute(&mut *conn)
            .await
            .map_err(DbError::from)?;
        }
        transaction_view(conn, id).await
    }
}

impl Command for IgnoreTransaction {
    const NAME: &'static str = "bank.ignore_transaction";
    const PERMISSION: Permission = Permission::InvoicesIssue;
    type Output = BankTransaction;

    fn audit_output(output: &BankTransaction) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &BankTransaction) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::BankTransaction, output.id))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<BankTransaction> {
        let reason = validate_reason(&self.reason)?;
        let user = ctx.actor().user_id.as_uuid();
        let conn = ctx.conn();
        let sql = "UPDATE bank_transactions SET status = 'ignored', decided_by = $2, \
                   decided_at = now(), ignore_reason = $3 \
                   WHERE id = $1 AND status = 'unmatched' RETURNING id";
        let id = decide(
            &mut *conn,
            sql,
            (self.transaction_id, Some(user), Some(reason)),
        )
        .await?;
        decided(conn, id, self.transaction_id).await
    }
}

impl Command for ReopenTransaction {
    const NAME: &'static str = "bank.reopen_transaction";
    const PERMISSION: Permission = Permission::InvoicesIssue;
    type Output = BankTransaction;

    fn audit_output(output: &BankTransaction) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &BankTransaction) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::BankTransaction, output.id))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<BankTransaction> {
        let conn = ctx.conn();
        let sql = "UPDATE bank_transactions SET status = 'unmatched', decided_by = $2, \
                   decided_at = NULL, ignore_reason = $3 \
                   WHERE id = $1 AND status <> 'unmatched' RETURNING id";
        let id = decide(&mut *conn, sql, (self.transaction_id, None, None)).await?;
        decided(conn, id, self.transaction_id).await
    }
}

pub fn check_allocations(amount: i64, allocations: &[Allocation]) -> AppResult<Vec<(Uuid, i64)>> {
    if !(1..=MAX_ALLOCATIONS).contains(&allocations.len()) {
        return Err(allocation_mismatch());
    }
    let mut checked = Vec::new();
    for allocation in allocations {
        let cents = parse_cents(allocation.amount.trim()).ok_or_else(allocation_mismatch)?;
        if cents.signum() != amount.signum() {
            return Err(allocation_mismatch());
        }
        checked.push((allocation.document_id, cents));
    }
    let total: i64 = checked.iter().map(|(_, cents)| cents).sum();
    if total != amount {
        return Err(allocation_mismatch());
    }
    Ok(checked)
}

fn reference(row: &TransactionRow) -> Option<String> {
    row.bank_ref.clone().or_else(|| row.end_to_end_id.clone())
}

async fn locked(batch: &mut Batch<'_>, id: Uuid, wanted: &[&str]) -> AppResult<TransactionRow> {
    let row = transaction_row(batch.conn(), id, true).await?;
    if wanted.contains(&row.status.as_str()) {
        Ok(row)
    } else {
        Err(transaction_not_open())
    }
}

async fn link(batch: &mut Batch<'_>, input: &MatchTransaction) -> AppResult<BankTransaction> {
    let row = locked(batch, input.transaction_id, &[UNMATCHED]).await?;
    let checked = check_allocations(row.cents()?, &input.allocations)?;
    let mut payment_ids = Vec::new();
    for (document_id, cents) in checked {
        let record = RecordPayment {
            document_id,
            amount: plain(cents),
            paid_on: row.booking_date.clone(),
            method: BANK_TRANSFER.into(),
            reference: reference(&row),
            note: None,
        };
        payment_ids.push(batch.run(record).await?.id);
    }
    let command = LinkBankTransaction {
        transaction_id: row.id,
        payment_ids,
    };
    batch.run(command).await
}

async fn unlink(batch: &mut Batch<'_>, input: &UnmatchTransaction) -> AppResult<BankTransaction> {
    let reason = validate_reason(&input.reason)?;
    let row = locked(batch, input.transaction_id, &[MATCHED, IGNORED]).await?;
    let open: Vec<Uuid> = sqlx::query_scalar(
        "SELECT m.payment_id FROM bank_matches m JOIN payments p ON p.id = m.payment_id \
         WHERE m.transaction_id = $1 AND p.voided_at IS NULL ORDER BY p.created_at, p.id",
    )
    .bind(row.id)
    .fetch_all(batch.conn())
    .await
    .map_err(DbError::from)?;
    for id in open {
        let void = VoidPayment {
            id,
            reason: reason.clone(),
        };
        batch.run(void).await?;
    }
    batch
        .run(ReopenTransaction {
            transaction_id: row.id,
        })
        .await
}

enum Work<'a> {
    Link(&'a MatchTransaction),
    Unlink(&'a UnmatchTransaction),
}

impl Work<'_> {
    fn audit(&self) -> (&'static str, Value) {
        let (name, input) = match self {
            Work::Link(input) => (LinkBankTransaction::NAME, serde_json::to_value(input)),
            Work::Unlink(input) => (ReopenTransaction::NAME, serde_json::to_value(input)),
        };
        (name, input.unwrap_or(Value::Null))
    }

    async fn perform(&self, batch: &mut Batch<'_>) -> AppResult<BankTransaction> {
        match self {
            Work::Link(input) => link(batch, input).await,
            Work::Unlink(input) => unlink(batch, input).await,
        }
    }
}

async fn in_batch(
    db: &Db,
    (actor, tenant, role): (Actor, TenantId, MembershipRole),
    work: Work<'_>,
) -> AppResult<BankTransaction> {
    let mut batch = Batch::begin(db, actor, tenant, role).await?;
    let result = if role_allows(role, Permission::InvoicesIssue) {
        work.perform(&mut batch).await
    } else {
        Err(denied())
    };
    match result {
        Ok(output) => {
            batch.commit().await?;
            Ok(output)
        }
        Err(error) => {
            let (name, input) = work.audit();
            batch.fail(name, &input, &error).await;
            Err(error)
        }
    }
}

pub async fn match_transaction(
    db: &Db,
    actor: Actor,
    tenant: TenantId,
    role: MembershipRole,
    input: MatchTransaction,
) -> AppResult<BankTransaction> {
    in_batch(db, (actor, tenant, role), Work::Link(&input)).await
}

pub async fn unmatch_transaction(
    db: &Db,
    actor: Actor,
    tenant: TenantId,
    role: MembershipRole,
    input: UnmatchTransaction,
) -> AppResult<BankTransaction> {
    in_batch(db, (actor, tenant, role), Work::Unlink(&input)).await
}

async fn candidates(db: &Db, tenant: TenantId, statement_id: Uuid) -> AppResult<Vec<Uuid>> {
    let mut tx = db.tenant_tx(tenant).await?;
    let conn = tx.conn();
    let known: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM bank_statements WHERE id = $1)")
            .bind(statement_id)
            .fetch_one(&mut *conn)
            .await
            .map_err(DbError::from)?;
    if !known {
        return Err(AppError::NotFound);
    }
    let ids = sqlx::query_scalar(
        "SELECT id FROM bank_transactions WHERE statement_id = $1 AND status = 'unmatched' \
         ORDER BY position",
    )
    .bind(statement_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(ids)
}

async fn exact_target(db: &Db, tenant: TenantId, id: Uuid) -> AppResult<Option<Allocation>> {
    let mut tx = db.tenant_tx(tenant).await?;
    let conn = tx.conn();
    let sql = format!("SELECT {TRANSACTION_COLUMNS} FROM bank_transactions WHERE id = $1");
    let row: TransactionRow = sqlx::query_as(&sql)
        .bind(id)
        .fetch_one(&mut *conn)
        .await
        .map_err(DbError::from)?;
    let open = open_items(&mut *conn).await?;
    tx.commit().await?;
    let suggestions = suggest(&row.facts()?, &open);
    let exact = suggestions.iter().find(|s| s.rule == MatchRule::Exact);
    let target = exact
        .filter(|_| auto_matchable(&suggestions))
        .map(|s| Allocation {
            document_id: s.document_id,
            amount: s.outstanding.clone(),
        });
    Ok(target)
}

pub async fn auto_match(
    db: &Db,
    actor: Actor,
    tenant: TenantId,
    role: MembershipRole,
    statement_id: Uuid,
) -> AppResult<AutoMatchResult> {
    if !role_allows(role, Permission::InvoicesIssue) {
        return Err(denied());
    }
    let mut result = AutoMatchResult::default();
    for transaction_id in candidates(db, tenant, statement_id).await? {
        let Some(allocation) = exact_target(db, tenant, transaction_id).await? else {
            continue;
        };
        let input = MatchTransaction {
            transaction_id,
            allocations: vec![allocation],
        };
        match match_transaction(db, actor, tenant, role, input).await {
            Ok(_) => result.matched.push(transaction_id),
            Err(error) => result.skipped.push(SkippedTransaction {
                transaction_id,
                code: error.code().to_string(),
            }),
        }
    }
    Ok(result)
}
