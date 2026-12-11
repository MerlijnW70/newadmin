use std::time::Duration;

use config::OutboxSettings;
use db::{Db, DbError};
use kernel::{AppResult, TenantId};
use serde_json::Value;
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::backoff::backoff;
use crate::handler::{HandlerError, OutboxEvent, Registry};

pub const MAX_ERROR_CHARS: usize = 500;
pub const UNKNOWN_HANDLER: &str = "handler is not registered";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeliveryReport {
    pub claimed: usize,
    pub delivered: usize,
    pub retried: usize,
    pub dead: usize,
    pub stale: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Claim {
    pub handler: String,
    pub attempts: i32,
    pub lease: String,
    pub event: OutboxEvent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Delivered,
    Retry { attempts: i32, delay: Duration },
    Dead { attempts: i32 },
}

type ClaimRow = (
    Uuid,
    String,
    i32,
    String,
    Uuid,
    String,
    Option<String>,
    Option<Uuid>,
    Value,
    String,
);

const CLAIM: &str = "WITH due AS ( \
     SELECT event_id, handler FROM outbox_deliveries \
     WHERE status = 'pending' AND available_at <= now() \
     ORDER BY available_at, event_id, handler LIMIT $1 FOR UPDATE SKIP LOCKED), \
     leased AS ( \
     UPDATE outbox_deliveries d SET available_at = now() + make_interval(secs => $2) \
     FROM due WHERE d.event_id = due.event_id AND d.handler = due.handler \
     RETURNING d.event_id, d.handler, d.attempts, d.available_at) \
     SELECT l.event_id, l.handler, l.attempts, \
     to_char(l.available_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), \
     e.tenant_id, e.topic, e.subject_type, e.subject_id, e.payload, \
     to_char(e.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') \
     FROM leased l JOIN outbox_events e ON e.id = l.event_id \
     ORDER BY e.created_at, l.event_id, l.handler";

const FINISH: &str = "UPDATE outbox_deliveries SET status = $4, attempts = $5, \
     last_error = $6, available_at = now() + make_interval(secs => $7), \
     delivered_at = CASE WHEN $4 = 'delivered' THEN now() END \
     WHERE event_id = $1 AND handler = $2 AND status = 'pending' \
     AND available_at = $3::timestamptz";

pub fn truncate_error(message: &str) -> String {
    message.chars().take(MAX_ERROR_CHARS).collect()
}

pub fn outcome(
    result: &Result<(), HandlerError>,
    claim: &Claim,
    settings: &OutboxSettings,
) -> Outcome {
    let attempts = claim.attempts.saturating_add(1);
    match result {
        Ok(()) => Outcome::Delivered,
        Err(HandlerError::Retryable(_)) if attempts.unsigned_abs() < settings.max_attempts => {
            let delay = backoff(attempts.unsigned_abs(), claim.event.id, &claim.handler);
            Outcome::Retry { attempts, delay }
        }
        Err(_) => Outcome::Dead { attempts },
    }
}

fn claim_of(row: ClaimRow) -> Claim {
    let (event_id, handler, attempts, lease, tenant, topic, kind, subject_id, payload, created) =
        row;
    let subject = kind
        .as_deref()
        .and_then(commands::SubjectType::parse)
        .zip(subject_id);
    Claim {
        handler,
        attempts,
        lease,
        event: OutboxEvent {
            id: event_id,
            tenant: TenantId::from_uuid(tenant),
            topic,
            subject,
            payload,
            created_at: created,
        },
    }
}

async fn route_event(
    conn: &mut PgConnection,
    registry: &Registry,
    (id, topic): (Uuid, String),
) -> Result<(), DbError> {
    let handlers = registry.names_for(&topic);
    sqlx::query(
        "INSERT INTO outbox_deliveries (event_id, handler, status, available_at) \
         SELECT $1, name, 'pending', now() FROM unnest($2::text[]) AS name \
         ON CONFLICT (event_id, handler) DO NOTHING",
    )
    .bind(id)
    .bind(handlers)
    .execute(&mut *conn)
    .await?;
    sqlx::query("UPDATE outbox_events SET routed_at = now() WHERE id = $1")
        .bind(id)
        .execute(conn)
        .await?;
    Ok(())
}

pub async fn route(db: &Db, registry: &Registry, batch: u32) -> AppResult<usize> {
    let mut tx = db.system_tx().await?;
    let events: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, topic FROM outbox_events WHERE routed_at IS NULL \
         ORDER BY created_at, id LIMIT $1 FOR UPDATE SKIP LOCKED",
    )
    .bind(i64::from(batch))
    .fetch_all(tx.conn())
    .await
    .map_err(DbError::from)?;
    let routed = events.len();
    for event in events {
        route_event(tx.conn(), registry, event).await?;
    }
    tx.commit().await?;
    Ok(routed)
}

pub async fn claim(db: &Db, settings: &OutboxSettings, limit: u32) -> AppResult<Vec<Claim>> {
    let mut tx = db.system_tx().await?;
    let rows: Vec<ClaimRow> = sqlx::query_as(CLAIM)
        .bind(i64::from(limit))
        .bind(settings.lease.as_secs_f64())
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(rows.into_iter().map(claim_of).collect())
}

pub async fn finish(
    db: &Db,
    claim: &Claim,
    outcome: Outcome,
    error: Option<&str>,
) -> AppResult<bool> {
    let (status, attempts, delay) = match outcome {
        Outcome::Delivered => ("delivered", claim.attempts, Duration::ZERO),
        Outcome::Retry { attempts, delay } => ("pending", attempts, delay),
        Outcome::Dead { attempts } => ("dead", attempts, Duration::ZERO),
    };
    let mut tx = db.system_tx().await?;
    let done = sqlx::query(FINISH)
        .bind(claim.event.id)
        .bind(&claim.handler)
        .bind(&claim.lease)
        .bind(status)
        .bind(attempts)
        .bind(error.map(truncate_error))
        .bind(delay.as_secs_f64())
        .execute(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(done.rows_affected() == 1)
}

fn message(result: &Result<(), HandlerError>) -> Option<&str> {
    match result {
        Ok(()) => None,
        Err(HandlerError::Retryable(text) | HandlerError::Permanent(text)) => Some(text),
    }
}

pub async fn deliver(
    db: &Db,
    registry: &Registry,
    settings: &OutboxSettings,
    limit: u32,
) -> AppResult<DeliveryReport> {
    let claims = claim(db, settings, limit).await?;
    let mut report = DeliveryReport {
        claimed: claims.len(),
        ..DeliveryReport::default()
    };
    for claim in &claims {
        let result = match registry.get(&claim.handler) {
            Some(handler) => handler.handle(&claim.event).await,
            None => Err(HandlerError::Permanent(UNKNOWN_HANDLER.into())),
        };
        let outcome = outcome(&result, claim, settings);
        if !finish(db, claim, outcome, message(&result)).await? {
            report.stale += 1;
            continue;
        }
        match outcome {
            Outcome::Delivered => report.delivered += 1,
            Outcome::Retry { .. } => report.retried += 1,
            Outcome::Dead { .. } => report.dead += 1,
        }
    }
    Ok(report)
}
