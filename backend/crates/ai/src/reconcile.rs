use bank::{TransactionsQuery, list_transactions};
use commands::PERMISSION_DENIED;
use config::AiSettings;
use db::{Db, DbError};
use kernel::Code;
use kernel::role_allows;
use kernel::{AppError, AppResult, Locale, MembershipRole, Permission, TenantId, UserId};
use uuid::Uuid;

use crate::agent::{ChatInput, ChatOutcome, run_turn};
use crate::provider::Provider;

pub const NOTHING_TO_RECONCILE: Code = Code::new("nothing_to_reconcile");
pub const PAGE: i64 = 200;

pub fn nothing_to_reconcile() -> AppError {
    AppError::Conflict {
        code: NOTHING_TO_RECONCILE,
        message: "The bank statement has no unmatched transactions without an exact match".into(),
    }
}

pub fn reconcile_message(locale: Locale, count: usize, statement_id: Uuid) -> String {
    match locale {
        Locale::Nl => format!(
            "Stem de {count} niet-gematchte transacties van bankafschrift {statement_id} af die \
             geen exacte match hebben."
        ),
        Locale::En => format!(
            "Reconcile the {count} unmatched transactions of bank statement {statement_id} that \
             have no exact match."
        ),
    }
}

async fn locale_of(
    db: &Db,
    user: UserId,
    tenant: TenantId,
    statement_id: Uuid,
) -> AppResult<Locale> {
    let mut tx = db.tenant_tx(tenant).await?;
    let found: Option<String> = sqlx::query_scalar(
        "SELECT COALESCE(u.locale, o.default_locale) FROM bank_statements s \
         JOIN organizations o ON o.id = s.organization_id LEFT JOIN users u ON u.id = $2 \
         WHERE s.id = $1",
    )
    .bind(statement_id)
    .bind(user.as_uuid())
    .fetch_optional(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    let locale = found.ok_or(AppError::NotFound)?;
    Locale::parse_field(&locale, "locale")
}

async fn open_count(db: &Db, tenant: TenantId, statement_id: Uuid) -> AppResult<usize> {
    let mut open = 0;
    let mut offset = 0;
    loop {
        let query = TransactionsQuery {
            status: Some(bank::model::UNMATCHED.into()),
            statement_id: Some(statement_id),
            limit: Some(PAGE),
            offset: Some(offset),
        };
        let page = list_transactions(db, tenant, query).await?;
        open += page
            .items
            .iter()
            .filter(|item| !item.auto_matchable)
            .count();
        offset += PAGE;
        let count = i64::try_from(page.count).map_err(|e| AppError::Internal(e.to_string()))?;
        if offset >= count {
            return Ok(open);
        }
    }
}

pub async fn reconcile_statement(
    db: &Db,
    provider: &dyn Provider,
    settings: &AiSettings,
    user: UserId,
    tenant: TenantId,
    role: MembershipRole,
    statement_id: Uuid,
) -> AppResult<ChatOutcome> {
    if !role_allows(role, Permission::InvoicesIssue) {
        return Err(AppError::Denied {
            code: PERMISSION_DENIED,
        });
    }
    let locale = locale_of(db, user, tenant, statement_id).await?;
    let count = open_count(db, tenant, statement_id).await?;
    if count == 0 {
        return Err(nothing_to_reconcile());
    }
    let input = ChatInput {
        message: reconcile_message(locale, count, statement_id),
        document_id: None,
    };
    run_turn(db, provider, settings, user, tenant, role, input).await
}
