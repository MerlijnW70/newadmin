use db::{Db, DbError};
use kernel::{AppError, AppResult};
use sqlx::types::Uuid;

pub const RATE_WINDOW_SECS: u64 = 60;
pub const RATE_RETENTION_HOURS: u64 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateDecision {
    Allowed,
    Limited { retry_after: u64 },
}

pub fn decide(count: i32, limit: u32, retry_after: u64) -> RateDecision {
    if i64::from(count) > i64::from(limit) {
        RateDecision::Limited { retry_after }
    } else {
        RateDecision::Allowed
    }
}

async fn count(db: &Db, grant_id: Uuid, limit: u32, at: Option<&str>) -> AppResult<RateDecision> {
    let mut tx = db.system_tx().await?;
    let (count, retry_after): (i32, i64) = sqlx::query_as(
        "WITH clock AS (SELECT COALESCE($2::timestamptz, now()) AS at) \
         INSERT INTO agent_rate (grant_id, window_start, count) \
         SELECT $1, date_trunc('minute', at), 1 FROM clock \
         ON CONFLICT (grant_id, window_start) DO UPDATE SET count = agent_rate.count + 1 \
         RETURNING count, (SELECT ceil(extract(epoch FROM \
             agent_rate.window_start + make_interval(secs => $3) - at))::bigint FROM clock)",
    )
    .bind(grant_id)
    .bind(at)
    .bind(RATE_WINDOW_SECS as f64)
    .fetch_one(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    let retry_after = u64::try_from(retry_after).map_err(|e| AppError::Internal(e.to_string()))?;
    Ok(decide(count, limit, retry_after))
}

pub async fn hit(db: &Db, grant_id: Uuid, limit: u32) -> AppResult<RateDecision> {
    count(db, grant_id, limit, None).await
}

pub async fn hit_at(db: &Db, grant_id: Uuid, limit: u32, at: &str) -> AppResult<RateDecision> {
    count(db, grant_id, limit, Some(at)).await
}

pub async fn prune_rate(db: &Db) -> AppResult<u64> {
    let mut tx = db.system_tx().await?;
    let deleted = sqlx::query(
        "DELETE FROM agent_rate WHERE window_start < now() - make_interval(hours => $1)",
    )
    .bind(RATE_RETENTION_HOURS as i32)
    .execute(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(deleted.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_is_a_minute_kept_for_a_day() {
        assert_eq!(RATE_WINDOW_SECS, 60);
        assert_eq!(RATE_RETENTION_HOURS, 24);
    }

    #[test]
    fn only_counts_above_the_limit_are_limited() {
        assert_eq!(decide(1, 1, 30), RateDecision::Allowed);
        assert_eq!(decide(2, 1, 30), RateDecision::Limited { retry_after: 30 });
        assert_eq!(decide(120, 120, 7), RateDecision::Allowed);
        assert_eq!(
            decide(121, 120, 7),
            RateDecision::Limited { retry_after: 7 }
        );
        assert_eq!(
            decide(i32::MAX, 10_000, 1),
            RateDecision::Limited { retry_after: 1 }
        );
    }
}
