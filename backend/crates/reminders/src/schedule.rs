use commands::AuditTrail;
use commands::topics::REMINDER_PREPARED;
use db::clock::business_date;
use db::{Db, DbError};
use documents::{INVOICE, ISSUED};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole, TenantId, UserId};
use payments::status::UNSETTLED;
use payments::validate::parse_cents;
use payments::{Receivable, ReceivablesQuery, receivables};
use serde_json::json;
use sqlx::PgConnection;
use sqlx::types::{Json, Uuid};

use crate::policy::{ReminderPolicy, load_policy};
use crate::send::{SendReminder, send_reminder};

pub const PAGE: i64 = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Round {
    pub prepared: Vec<Uuid>,
    pub cancelled: Vec<Uuid>,
    pub sent: Vec<Uuid>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::FromRow)]
pub struct History {
    pub handled: i32,
    pub pending: bool,
    pub since_sent: Option<i32>,
}

pub fn next_level(policy: &ReminderPolicy, history: &History, days_overdue: i64) -> Option<i32> {
    if !policy.enabled || history.pending {
        return None;
    }
    let level = history.handled + 1;
    let threshold = policy.level_days(level)?;
    if days_overdue < i64::from(threshold) {
        return None;
    }
    if history
        .since_sent
        .is_some_and(|days| days < policy.min_gap_days)
    {
        return None;
    }
    Some(level)
}

async fn unsettled(db: &Db, tenant: TenantId) -> AppResult<Vec<Receivable>> {
    let mut all = Vec::new();
    loop {
        let query = ReceivablesQuery {
            status: Some(UNSETTLED.into()),
            client_id: None,
            limit: Some(PAGE),
            offset: Some(i64::try_from(all.len()).unwrap_or(i64::MAX)),
        };
        let page = receivables(db, tenant, query).await?;
        let done = page.items.is_empty();
        all.extend(page.items);
        if done || all.len() >= page.count {
            return Ok(all);
        }
    }
}

async fn history(conn: &mut PgConnection, document_id: Uuid) -> AppResult<History> {
    let sql = format!(
        "SELECT COALESCE(MAX(level) FILTER (WHERE status IN ('sent', 'dismissed')), 0) \
         AS handled, COALESCE(bool_or(status = 'pending'), false) AS pending, \
         {} - {} AS since_sent FROM reminders WHERE document_id = $1",
        business_date("now()"),
        business_date("MAX(decided_at) FILTER (WHERE status = 'sent')"),
    );
    let found = sqlx::query_as(&sql)
        .bind(document_id)
        .fetch_one(conn)
        .await
        .map_err(DbError::from)?;
    Ok(found)
}

async fn insert(
    conn: &mut PgConnection,
    tenant: TenantId,
    receivable: &Receivable,
    level: i32,
) -> AppResult<Option<Uuid>> {
    let cents = parse_cents(&receivable.outstanding)
        .ok_or_else(|| AppError::Internal("unreadable outstanding amount".into()))?;
    let days = i32::try_from(receivable.days_overdue)
        .map_err(|_| AppError::Internal("days overdue out of range".into()))?;
    let id: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO reminders (tenant_id, document_id, level, outstanding_cents, days_overdue) \
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING RETURNING id",
    )
    .bind(tenant.as_uuid())
    .bind(receivable.document_id)
    .bind(level)
    .bind(cents)
    .bind(days)
    .fetch_optional(&mut *conn)
    .await
    .map_err(DbError::from)?;
    if let Some(id) = id {
        let payload = json!({
            "reminder_id": id,
            "document_id": receivable.document_id,
            "level": level,
        });
        sqlx::query(
            "INSERT INTO outbox_events (tenant_id, topic, subject_type, subject_id, payload) \
             VALUES ($1, $2, 'document', $3, $4)",
        )
        .bind(tenant.as_uuid())
        .bind(REMINDER_PREPARED)
        .bind(receivable.document_id)
        .bind(Json(payload))
        .execute(conn)
        .await
        .map_err(DbError::from)?;
    }
    Ok(id)
}

async fn issued(conn: &mut PgConnection, ids: &[Uuid]) -> AppResult<Vec<Uuid>> {
    let found = sqlx::query_scalar(
        "SELECT id FROM documents WHERE id = ANY($1) AND kind = $2 AND status = $3",
    )
    .bind(ids)
    .bind(INVOICE)
    .bind(ISSUED)
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    Ok(found)
}

async fn cancel_settled(conn: &mut PgConnection, open: &[Uuid]) -> AppResult<Vec<Uuid>> {
    let cancelled = sqlx::query_scalar(
        "UPDATE reminders SET status = 'cancelled', decided_at = now() \
         WHERE status = 'pending' AND NOT (document_id = ANY($1)) RETURNING id",
    )
    .bind(open)
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    Ok(cancelled)
}

async fn sender(db: &Db, tenant: TenantId, user: Uuid) -> AppResult<Option<MembershipRole>> {
    let mut tx = db.tenant_tx(tenant).await?;
    let role: Option<String> = sqlx::query_scalar(
        "SELECT role FROM memberships WHERE organization_id = $1 AND user_id = $2",
    )
    .bind(tenant.as_uuid())
    .bind(user)
    .fetch_optional(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    let role = role
        .map(|role| role.parse::<MembershipRole>())
        .transpose()?;
    Ok(role.filter(|role| matches!(role, MembershipRole::Owner | MembershipRole::Admin)))
}

async fn auto_send(db: &Db, tenant: TenantId, user: Uuid, prepared: &[Uuid]) -> Vec<Uuid> {
    let role = match sender(db, tenant, user).await {
        Ok(Some(role)) => role,
        Ok(None) => return Vec::new(),
        Err(error) => {
            tracing::warn!(
                code = error.code().as_str(),
                "reminder auto-send sender lookup failed"
            );
            return Vec::new();
        }
    };
    let actor = Actor {
        user_id: UserId::from_uuid(user),
        kind: ActorKind::Human,
    };
    let mut sent = Vec::new();
    for id in prepared {
        let input = SendReminder { reminder_id: *id };
        let trail = AuditTrail::default();
        match send_reminder(db, (actor, tenant, role), trail, input, true).await {
            Ok(_) => sent.push(*id),
            Err(error) => {
                tracing::warn!(id = %id, code = error.code().as_str(), "reminder auto-send failed")
            }
        }
    }
    sent
}

pub async fn prepare_due(db: &Db, tenant: TenantId) -> AppResult<Round> {
    let open = unsettled(db, tenant).await?;
    let ids: Vec<Uuid> = open
        .iter()
        .map(|receivable| receivable.document_id)
        .collect();
    let mut tx = db.tenant_tx(tenant).await?;
    let conn = tx.conn();
    let policy = load_policy(&mut *conn, tenant).await?;
    let cancelled = cancel_settled(&mut *conn, &ids).await?;
    let issued = issued(&mut *conn, &ids).await?;
    let mut prepared = Vec::new();
    let due = open
        .iter()
        .filter(|receivable| receivable.overdue && issued.contains(&receivable.document_id));
    for receivable in due {
        let found = history(&mut *conn, receivable.document_id).await?;
        if let Some(level) = next_level(&policy, &found, receivable.days_overdue)
            && let Some(id) = insert(&mut *conn, tenant, receivable, level).await?
        {
            prepared.push(id);
        }
    }
    tx.commit().await?;
    let sent = match policy.auto_send_by.filter(|_| policy.auto_send) {
        Some(user) => auto_send(db, tenant, user, &prepared).await,
        None => Vec::new(),
    };
    Ok(Round {
        prepared,
        cancelled,
        sent,
    })
}
