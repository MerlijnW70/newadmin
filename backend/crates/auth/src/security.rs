use std::net::IpAddr;

use db::{Db, DbError};
use kernel::{AppError, UserId};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::codes::SESSION_IS_CURRENT;
use crate::device::owns_device;
use crate::events::{EventContext, EventKind, record_event};
use crate::session::SESSION_IDLE;
use crate::token::Token;

pub const DEFAULT_EVENT_LIMIT: i64 = 50;
pub const MAX_EVENT_LIMIT: i64 = 200;

const STAMP: &str = "'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema, sqlx::FromRow)]
pub struct SessionView {
    pub id: Uuid,
    #[schema(format = DateTime)]
    pub created_at: String,
    #[schema(format = DateTime)]
    pub last_seen_at: String,
    #[schema(format = DateTime)]
    pub expires_at: String,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    pub current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema, sqlx::FromRow)]
pub struct DeviceView {
    pub id: Uuid,
    #[schema(format = DateTime)]
    pub created_at: String,
    #[schema(format = DateTime)]
    pub last_used_at: String,
    #[schema(format = DateTime)]
    pub expires_at: String,
    pub current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema, sqlx::FromRow)]
pub struct EventView {
    pub id: i64,
    pub kind: String,
    #[schema(format = DateTime)]
    pub created_at: String,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    pub device: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct EventPage {
    pub items: Vec<EventView>,
    pub next_before_id: Option<i64>,
}

fn stamp(column: &str) -> String {
    format!("to_char({column} AT TIME ZONE 'UTC', {STAMP}) AS {column}")
}

pub async fn request_context(
    db: &Db,
    user: UserId,
    ip: IpAddr,
    user_agent: Option<&str>,
    device: Option<&Token>,
) -> Result<EventContext, AppError> {
    let trusted = match device {
        Some(token) => {
            let mut tx = db.system_tx().await?;
            let owned = owns_device(tx.conn(), token, user).await?;
            tx.commit().await?;
            owned
        }
        None => false,
    };
    Ok(EventContext::new(ip, user_agent, trusted))
}

pub async fn list_sessions(
    db: &Db,
    user: UserId,
    current_token: &Token,
) -> Result<Vec<SessionView>, AppError> {
    let sql = format!(
        "SELECT id, {}, {}, {}, host(ip) AS ip, user_agent, token_hash = $2 AS current \
         FROM sessions WHERE user_id = $1 AND expires_at > now() \
           AND last_seen_at > now() - make_interval(secs => $3) \
         ORDER BY last_seen_at DESC, created_at DESC, id",
        stamp("created_at"),
        stamp("last_seen_at"),
        stamp("expires_at"),
    );
    let mut tx = db.system_tx().await?;
    let items = sqlx::query_as(&sql)
        .bind(user.as_uuid())
        .bind(current_token.hash().as_slice())
        .bind(SESSION_IDLE.as_secs_f64())
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(items)
}

pub async fn revoke_session_by_id(
    db: &Db,
    user: UserId,
    current_token: &Token,
    id: Uuid,
    ctx: &EventContext,
) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    let current: Option<bool> =
        sqlx::query_scalar("SELECT token_hash = $3 FROM sessions WHERE id = $1 AND user_id = $2")
            .bind(id)
            .bind(user.as_uuid())
            .bind(current_token.hash().as_slice())
            .fetch_optional(tx.conn())
            .await
            .map_err(DbError::from)?;
    match current {
        None => return Err(AppError::NotFound),
        Some(true) => {
            return Err(AppError::Conflict {
                code: SESSION_IS_CURRENT,
                message: "Sign out to end the current session".into(),
            });
        }
        Some(false) => {}
    }
    sqlx::query("DELETE FROM sessions WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(user.as_uuid())
        .execute(tx.conn())
        .await
        .map_err(DbError::from)?;
    record_event(tx.conn(), EventKind::SessionRevoked, Some(user), ctx).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn revoke_other_sessions(
    db: &Db,
    user: UserId,
    current_token: &Token,
    ctx: &EventContext,
) -> Result<u64, AppError> {
    let mut tx = db.system_tx().await?;
    let revoked = sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND token_hash <> $2")
        .bind(user.as_uuid())
        .bind(current_token.hash().as_slice())
        .execute(tx.conn())
        .await
        .map_err(DbError::from)?
        .rows_affected();
    record_event(tx.conn(), EventKind::SessionsRevoked, Some(user), ctx).await?;
    tx.commit().await?;
    Ok(revoked)
}

pub async fn list_devices(
    db: &Db,
    user: UserId,
    current_device_hash: Option<[u8; 32]>,
) -> Result<Vec<DeviceView>, AppError> {
    let sql = format!(
        "SELECT id, {}, {}, {}, token_hash IS NOT DISTINCT FROM $2 AS current \
         FROM trusted_devices WHERE user_id = $1 AND expires_at > now() \
         ORDER BY last_used_at DESC, created_at DESC, id",
        stamp("created_at"),
        stamp("last_used_at"),
        stamp("expires_at"),
    );
    let mut tx = db.system_tx().await?;
    let items = sqlx::query_as(&sql)
        .bind(user.as_uuid())
        .bind(current_device_hash.as_ref().map(|hash| hash.as_slice()))
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(items)
}

pub async fn revoke_device(
    db: &Db,
    user: UserId,
    id: Uuid,
    ctx: &EventContext,
) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    let removed = sqlx::query("DELETE FROM trusted_devices WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(user.as_uuid())
        .execute(tx.conn())
        .await
        .map_err(DbError::from)?
        .rows_affected();
    if removed == 0 {
        return Err(AppError::NotFound);
    }
    record_event(tx.conn(), EventKind::DeviceRevoked, Some(user), ctx).await?;
    tx.commit().await?;
    Ok(())
}

pub fn event_limit(limit: Option<i64>) -> i64 {
    limit
        .unwrap_or(DEFAULT_EVENT_LIMIT)
        .clamp(1, MAX_EVENT_LIMIT)
}

pub async fn list_events(
    db: &Db,
    user: UserId,
    before_id: Option<i64>,
    limit: Option<i64>,
) -> Result<EventPage, AppError> {
    let limit = event_limit(limit);
    let sql = format!(
        "SELECT id, kind, {}, host(ip) AS ip, user_agent, device FROM auth_events \
         WHERE user_id = $1 AND ($2::bigint IS NULL OR id < $2) \
         ORDER BY id DESC LIMIT $3",
        stamp("created_at"),
    );
    let mut tx = db.system_tx().await?;
    let mut items: Vec<EventView> = sqlx::query_as(&sql)
        .bind(user.as_uuid())
        .bind(before_id)
        .bind(limit + 1)
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    let keep = usize::try_from(limit).map_err(|e| AppError::Internal(e.to_string()))?;
    let more = items.len() > keep;
    items.truncate(keep);
    let next_before_id = if more {
        items.last().map(|item| item.id)
    } else {
        None
    };
    Ok(EventPage {
        items,
        next_before_id,
    })
}
