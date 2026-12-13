use db::clock::{business_date, business_start};
use db::{Db, DbError};
use kernel::codes::AI_BUDGET_EXHAUSTED;
use kernel::{AppError, AppResult, TenantId};
use sqlx::PgConnection;

pub fn exhausted() -> AppError {
    AppError::LimitReached {
        code: AI_BUDGET_EXHAUSTED,
    }
}

pub async fn spent_today(conn: &mut PgConnection, tenant: TenantId) -> AppResult<u64> {
    let sql = format!(
        "SELECT COALESCE(sum(input_tokens + output_tokens), 0)::bigint FROM ai_usage \
         WHERE organization_id = $1 AND created_at >= {}",
        business_start(&business_date("now()")),
    );
    let spent: i64 = sqlx::query_scalar(&sql)
        .bind(tenant.as_uuid())
        .fetch_one(conn)
        .await
        .map_err(DbError::from)?;
    u64::try_from(spent).map_err(|error| AppError::Internal(error.to_string()))
}

pub async fn ensure_within(
    conn: &mut PgConnection,
    tenant: TenantId,
    budget: u64,
) -> AppResult<()> {
    if spent_today(conn, tenant).await? >= budget {
        return Err(exhausted());
    }
    Ok(())
}

pub async fn check(db: &Db, tenant: TenantId, budget: Option<u64>, used: u64) -> AppResult<()> {
    let Some(budget) = budget else {
        return Ok(());
    };
    let mut tx = db.tenant_tx(tenant).await?;
    let result = ensure_within(tx.conn(), tenant, budget.saturating_sub(used)).await;
    tx.commit().await?;
    result
}
