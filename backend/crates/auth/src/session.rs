use std::time::{Duration, SystemTime, UNIX_EPOCH};

use db::Db;
use kernel::{AppError, TenantId, UserId};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::events::EventContext;
use crate::reauth::STEP_UP_WINDOW;
use crate::token::{Token, constant_time_eq};

pub const SESSION_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);
pub const SESSION_IDLE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
pub const TOUCH_INTERVAL: Duration = Duration::from_secs(5 * 60);

#[derive(Debug)]
pub struct NewSession {
    pub token: Token,
    pub csrf: Token,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub user_id: UserId,
    pub active_organization_id: Option<TenantId>,
    pub csrf_hash: [u8; 32],
    pub authenticated_at: SystemTime,
    pub fresh: bool,
}

pub fn instant_of(micros: i64) -> Result<SystemTime, AppError> {
    let micros = u64::try_from(micros)
        .map_err(|_| AppError::Internal("stored timestamp is before the epoch".into()))?;
    Ok(UNIX_EPOCH + Duration::from_micros(micros))
}

pub(crate) async fn insert_session(
    conn: &mut PgConnection,
    user: UserId,
    active_org: Option<TenantId>,
    context: &EventContext,
    device_hash: Option<[u8; 32]>,
) -> Result<NewSession, AppError> {
    let session = NewSession {
        token: Token::generate(),
        csrf: Token::generate(),
    };
    sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, active_organization_id, csrf_hash, expires_at, \
             ip, user_agent, device_hash, authenticated_at) \
         VALUES ($1, $2, $3, $4, now() + make_interval(secs => $5), $6::inet, $7, $8, now())",
    )
    .bind(session.token.hash().as_slice())
    .bind(user.as_uuid())
    .bind(active_org.map(|org| org.as_uuid()))
    .bind(session.csrf.hash().as_slice())
    .bind(SESSION_TTL.as_secs_f64())
    .bind(context.ip.to_string())
    .bind(context.user_agent.as_deref())
    .bind(device_hash.as_ref().map(|hash| hash.as_slice()))
    .execute(conn)
    .await
    .map_err(db::DbError::from)?;
    Ok(session)
}

pub async fn create_session(
    db: &Db,
    user: UserId,
    active_org: Option<TenantId>,
    context: &EventContext,
    device_hash: Option<[u8; 32]>,
) -> Result<NewSession, AppError> {
    let mut tx = db.system_tx().await?;
    let session = insert_session(tx.conn(), user, active_org, context, device_hash).await?;
    tx.commit().await?;
    Ok(session)
}

pub(crate) async fn mark_authenticated(
    conn: &mut PgConnection,
    user: UserId,
    token: &Token,
) -> Result<(), AppError> {
    let refreshed = sqlx::query(
        "UPDATE sessions SET authenticated_at = now() WHERE token_hash = $1 AND user_id = $2",
    )
    .bind(token.hash().as_slice())
    .bind(user.as_uuid())
    .execute(conn)
    .await
    .map_err(db::DbError::from)?
    .rows_affected();
    if refreshed == 0 {
        return Err(AppError::Unauthorized);
    }
    Ok(())
}

type SessionRow = (Uuid, Option<Uuid>, Vec<u8>, bool, i64, bool);

pub async fn resolve_session(db: &Db, token: &Token) -> Result<Option<SessionInfo>, AppError> {
    let hash = token.hash();
    let mut tx = db.system_tx().await?;
    let row: Option<SessionRow> = sqlx::query_as(
        "SELECT s.user_id, s.active_organization_id, s.csrf_hash, \
                s.last_seen_at < now() - make_interval(secs => $3), \
                (extract(epoch FROM s.authenticated_at) * 1000000)::bigint, \
                s.authenticated_at > now() - make_interval(secs => $4) \
         FROM sessions s JOIN users u ON u.id = s.user_id \
         WHERE s.token_hash = $1 AND s.expires_at > now() \
           AND s.last_seen_at > now() - make_interval(secs => $2) \
           AND u.disabled_at IS NULL",
    )
    .bind(hash.as_slice())
    .bind(SESSION_IDLE.as_secs_f64())
    .bind(TOUCH_INTERVAL.as_secs_f64())
    .bind(STEP_UP_WINDOW.as_secs_f64())
    .fetch_optional(tx.conn())
    .await
    .map_err(db::DbError::from)?;
    let Some((user_id, active_org, csrf_hash, stale, authenticated_at, fresh)) = row else {
        return Ok(None);
    };
    if stale {
        sqlx::query("UPDATE sessions SET last_seen_at = now() WHERE token_hash = $1")
            .bind(hash.as_slice())
            .execute(tx.conn())
            .await
            .map_err(db::DbError::from)?;
    }
    tx.commit().await?;
    let csrf_hash = csrf_hash
        .try_into()
        .map_err(|_| AppError::Internal("stored csrf hash has the wrong length".into()))?;
    Ok(Some(SessionInfo {
        user_id: UserId::from_uuid(user_id),
        active_organization_id: active_org.map(TenantId::from_uuid),
        csrf_hash,
        authenticated_at: instant_of(authenticated_at)?,
        fresh,
    }))
}

pub fn verify_csrf(info: &SessionInfo, csrf: &str) -> bool {
    Token::decode(csrf).is_some_and(|token| constant_time_eq(&token.hash(), &info.csrf_hash))
}

pub async fn revoke_session(db: &Db, token: &Token) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
        .bind(token.hash().as_slice())
        .execute(tx.conn())
        .await
        .map_err(db::DbError::from)?;
    tx.commit().await?;
    Ok(())
}

pub async fn revoke_all_for_user(db: &Db, user: UserId) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    sqlx::query("DELETE FROM sessions WHERE user_id = $1")
        .bind(user.as_uuid())
        .execute(tx.conn())
        .await
        .map_err(db::DbError::from)?;
    tx.commit().await?;
    Ok(())
}

pub async fn set_active_organization(
    db: &Db,
    token: &Token,
    org: TenantId,
) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    let updated = sqlx::query(
        "UPDATE sessions s SET active_organization_id = $2 \
         WHERE s.token_hash = $1 AND EXISTS ( \
             SELECT 1 FROM memberships m \
             WHERE m.user_id = s.user_id AND m.organization_id = $2)",
    )
    .bind(token.hash().as_slice())
    .bind(org.as_uuid())
    .execute(tx.conn())
    .await
    .map_err(db::DbError::from)?
    .rows_affected();
    if updated == 0 {
        return Err(AppError::Forbidden);
    }
    tx.commit().await?;
    Ok(())
}

pub async fn rotate(db: &Db, token: &Token) -> Result<NewSession, AppError> {
    let session = NewSession {
        token: Token::generate(),
        csrf: Token::generate(),
    };
    let mut tx = db.system_tx().await?;
    let rotated = sqlx::query(
        "WITH old AS ( \
             DELETE FROM sessions s USING users u \
             WHERE s.token_hash = $1 AND u.id = s.user_id AND s.expires_at > now() \
               AND s.last_seen_at > now() - make_interval(secs => $2) \
               AND u.disabled_at IS NULL \
             RETURNING s.user_id, s.active_organization_id, s.ip, s.user_agent, s.device_hash, \
                 s.authenticated_at) \
         INSERT INTO sessions (token_hash, user_id, active_organization_id, csrf_hash, \
             expires_at, ip, user_agent, device_hash, authenticated_at) \
         SELECT $3, user_id, active_organization_id, $4, now() + make_interval(secs => $5), \
             ip, user_agent, device_hash, authenticated_at FROM old",
    )
    .bind(token.hash().as_slice())
    .bind(SESSION_IDLE.as_secs_f64())
    .bind(session.token.hash().as_slice())
    .bind(session.csrf.hash().as_slice())
    .bind(SESSION_TTL.as_secs_f64())
    .execute(tx.conn())
    .await
    .map_err(db::DbError::from)?
    .rows_affected();
    if rotated == 0 {
        return Err(AppError::Unauthorized);
    }
    tx.commit().await?;
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifetimes_match_the_policy() {
        assert_eq!(SESSION_TTL.as_secs(), 2_592_000);
        assert_eq!(SESSION_IDLE.as_secs(), 604_800);
        assert_eq!(TOUCH_INTERVAL.as_secs(), 300);
    }

    #[test]
    fn csrf_matches_only_the_right_token() {
        let csrf = Token::generate();
        let other = Token::generate();
        let info = SessionInfo {
            user_id: UserId::new(),
            active_organization_id: None,
            csrf_hash: csrf.hash(),
            authenticated_at: UNIX_EPOCH,
            fresh: false,
        };
        assert!(verify_csrf(&info, &csrf.encode()));
        assert!(!verify_csrf(&info, &other.encode()));
        assert!(!verify_csrf(&info, "garbage"));
        assert!(!verify_csrf(&info, ""));
    }

    #[test]
    fn stored_microseconds_become_an_instant() {
        let at = UNIX_EPOCH + Duration::from_micros(1_700_000_000_123_456);
        assert_eq!(instant_of(1_700_000_000_123_456).unwrap(), at);
        assert_eq!(instant_of(0).unwrap(), UNIX_EPOCH);
        let error = AppError::Internal("stored timestamp is before the epoch".into());
        assert_eq!(instant_of(-1).unwrap_err(), error);
    }
}
