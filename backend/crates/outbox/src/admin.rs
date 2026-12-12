use commands::{Command, CommandCtx, SubjectType, after_state};
use db::{Db, DbError};
use kernel::Code;
use kernel::{AppError, AppResult, Permission, TenantId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

pub const STATUSES: [&str; 3] = ["pending", "delivered", "dead"];
pub use kernel::codes::INVALID_STATUS;
pub const DELIVERY_NOT_DEAD: Code = Code::new("delivery_not_dead");
pub const DEFAULT_LIMIT: i64 = 50;
pub const MIN_LIMIT: i64 = 1;
pub const MAX_LIMIT: i64 = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct DeliveryEntry {
    pub event_id: Uuid,
    pub handler: String,
    pub topic: String,
    pub subject_type: Option<SubjectType>,
    pub subject_id: Option<Uuid>,
    pub status: String,
    pub attempts: i32,
    pub last_error: Option<String>,
    #[schema(format = DateTime)]
    pub available_at: String,
    #[schema(format = DateTime)]
    pub delivered_at: Option<String>,
    #[schema(format = DateTime)]
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RetryDelivery {
    pub event_id: Uuid,
    pub handler: String,
}

#[derive(Debug, sqlx::FromRow)]
struct EntryRow {
    event_id: Uuid,
    handler: String,
    topic: String,
    subject_type: Option<String>,
    subject_id: Option<Uuid>,
    status: String,
    attempts: i32,
    last_error: Option<String>,
    available_at: String,
    delivered_at: Option<String>,
    created_at: String,
}

const ENTRY_SELECT: &str = "SELECT d.event_id, d.handler, e.topic, e.subject_type, \
     e.subject_id, d.status, d.attempts, d.last_error, \
     to_char(d.available_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS available_at, \
     to_char(d.delivered_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS delivered_at, \
     to_char(e.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS created_at \
     FROM outbox_deliveries d JOIN outbox_events e ON e.id = d.event_id";

pub fn invalid_status() -> AppError {
    AppError::BadRequest {
        code: INVALID_STATUS,
        message: "Status must be pending, delivered or dead".into(),
    }
}

pub fn delivery_not_dead() -> AppError {
    AppError::Conflict {
        code: DELIVERY_NOT_DEAD,
        message: "Only a dead delivery can be retried".into(),
    }
}

pub fn check_status(status: Option<&str>) -> AppResult<Option<&str>> {
    match status {
        Some(status) if !STATUSES.contains(&status) => Err(invalid_status()),
        status => Ok(status),
    }
}

pub fn clamp_limit(limit: Option<i64>) -> i64 {
    limit.unwrap_or(DEFAULT_LIMIT).clamp(MIN_LIMIT, MAX_LIMIT)
}

fn entry(row: EntryRow) -> DeliveryEntry {
    let subject = row
        .subject_type
        .as_deref()
        .and_then(SubjectType::parse)
        .zip(row.subject_id);
    DeliveryEntry {
        event_id: row.event_id,
        handler: row.handler,
        topic: row.topic,
        subject_type: subject.map(|(kind, _)| kind),
        subject_id: subject.map(|(_, id)| id),
        status: row.status,
        attempts: row.attempts,
        last_error: row.last_error,
        available_at: row.available_at,
        delivered_at: row.delivered_at,
        created_at: row.created_at,
    }
}

pub async fn list_deliveries(
    db: &Db,
    tenant: TenantId,
    status: Option<&str>,
    limit: Option<i64>,
) -> AppResult<Vec<DeliveryEntry>> {
    let status = check_status(status)?;
    let mut tx = db.tenant_tx(tenant).await?;
    let sql = format!(
        "{ENTRY_SELECT} WHERE e.tenant_id = $1 AND ($2::text IS NULL OR d.status = $2) \
         ORDER BY e.created_at DESC, d.event_id, d.handler LIMIT $3"
    );
    let rows: Vec<EntryRow> = sqlx::query_as(&sql)
        .bind(tenant.as_uuid())
        .bind(status)
        .bind(clamp_limit(limit))
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(rows.into_iter().map(entry).collect())
}

async fn load_entry(
    conn: &mut PgConnection,
    event_id: Uuid,
    handler: &str,
) -> AppResult<Option<DeliveryEntry>> {
    let sql = format!("{ENTRY_SELECT} WHERE d.event_id = $1 AND d.handler = $2");
    let row: Option<EntryRow> = sqlx::query_as(&sql)
        .bind(event_id)
        .bind(handler)
        .fetch_optional(conn)
        .await
        .map_err(DbError::from)?;
    Ok(row.map(entry))
}

impl Command for RetryDelivery {
    const NAME: &'static str = "outbox.retry_delivery";
    const PERMISSION: Permission = Permission::OrgManage;
    type Output = DeliveryEntry;

    fn audit_output(output: &DeliveryEntry) -> Option<Value> {
        after_state(output)
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<DeliveryEntry> {
        let conn = ctx.conn();
        let reset = sqlx::query(
            "UPDATE outbox_deliveries SET status = 'pending', attempts = 0, \
             available_at = now(), last_error = NULL \
             WHERE event_id = $1 AND handler = $2 AND status = 'dead'",
        )
        .bind(self.event_id)
        .bind(&self.handler)
        .execute(&mut *conn)
        .await
        .map_err(DbError::from)?;
        let found = load_entry(conn, self.event_id, &self.handler).await?;
        match found {
            Some(entry) if reset.rows_affected() == 1 => Ok(entry),
            Some(_) => Err(delivery_not_dead()),
            None => Err(AppError::NotFound),
        }
    }
}
