use db::{Db, DbError};
use kernel::{AppError, AppResult, TenantId, UserId};
use uuid::Uuid;

use crate::provider::{Mode, Usage};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageRecord<'a> {
    pub tenant: TenantId,
    pub user: UserId,
    pub mode: Mode,
    pub model: &'a str,
    pub rounds: u32,
    pub usage: Usage,
}

fn tokens(value: u64) -> AppResult<i64> {
    i64::try_from(value).map_err(|error| AppError::Internal(error.to_string()))
}

pub async fn record_usage(db: &Db, record: &UsageRecord<'_>) -> AppResult<Uuid> {
    let usage = &record.usage;
    let mut tx = db.tenant_tx(record.tenant).await?;
    let id = sqlx::query_scalar(
        "INSERT INTO ai_usage (organization_id, user_id, mode, model, rounds, input_tokens, \
         output_tokens, cache_read_input_tokens, cache_creation_input_tokens) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
    )
    .bind(record.tenant.as_uuid())
    .bind(record.user.as_uuid())
    .bind(record.mode.as_str())
    .bind(record.model)
    .bind(i32::try_from(record.rounds).map_err(|error| AppError::Internal(error.to_string()))?)
    .bind(tokens(usage.input_tokens)?)
    .bind(tokens(usage.output_tokens)?)
    .bind(tokens(usage.cache_read_input_tokens)?)
    .bind(tokens(usage.cache_creation_input_tokens)?)
    .fetch_one(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(id)
}
