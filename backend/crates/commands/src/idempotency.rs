use std::future::Future;

use db::DbError;
use kernel::Code;
use kernel::{AppError, AppResult};
use sqlx::PgConnection;
use sqlx::types::Uuid;

pub const IN_PROGRESS: Code = Code::new("idempotency_in_progress");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdempotencyClaim {
    pub id: Uuid,
}

tokio::task_local! {
    static IDEMPOTENCY: Option<IdempotencyClaim>;
}

pub async fn scope<F: Future>(claim: IdempotencyClaim, future: F) -> F::Output {
    IDEMPOTENCY.scope(Some(claim), future).await
}

pub fn current() -> Option<IdempotencyClaim> {
    IDEMPOTENCY.try_with(|claim| *claim).ok().flatten()
}

pub fn in_progress() -> AppError {
    AppError::Conflict {
        code: IN_PROGRESS,
        message: "A request with this idempotency key is still in progress".into(),
    }
}

pub(crate) async fn mark_effect(
    conn: &mut PgConnection,
    claim: IdempotencyClaim,
    audit_id: Option<i64>,
) -> AppResult<()> {
    let marked = sqlx::query(
        "UPDATE idempotency_keys SET effect_committed_at = now(), audit_id = $2 \
         WHERE id = $1 AND effect_committed_at IS NULL",
    )
    .bind(claim.id)
    .bind(audit_id)
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    if marked.rows_affected() == 0 {
        return Err(in_progress());
    }
    Ok(())
}
