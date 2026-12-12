use db::{Db, DbError};
use documents::{Document, amounts_due};
use kernel::money::{Currency, Money};
use kernel::{AppError, AppResult, TenantId};
use numbering::{Date, parse_date};
use payments::summarize;
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

pub const PENDING: &str = "pending";
pub const SENT: &str = "sent";
pub const DISMISSED: &str = "dismissed";
pub const CANCELLED: &str = "cancelled";
pub const STATUSES: [&str; 4] = [PENDING, SENT, DISMISSED, CANCELLED];
pub const INVALID_STATUS: &str = "invalid_status";

const COLUMNS: &str = "r.id, r.document_id, d.number, c.name AS client_name, r.level, r.status, \
     r.outstanding_cents, r.days_overdue, \
     to_char(r.prepared_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS prepared_at, \
     to_char(r.decided_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS decided_at, \
     r.decided_by, r.mail_id";

const FROM: &str = "FROM reminders r JOIN documents d ON d.id = r.document_id \
     JOIN clients c ON c.id = d.client_id";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ReminderView {
    pub id: Uuid,
    pub document_id: Uuid,
    pub number: String,
    pub client_name: String,
    pub level: i32,
    pub status: String,
    pub outstanding: String,
    pub days_overdue: i32,
    #[schema(format = DateTime)]
    pub prepared_at: String,
    #[schema(format = DateTime)]
    pub decided_at: Option<String>,
    pub decided_by: Option<Uuid>,
    pub mail_id: Option<Uuid>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ReminderQuery {
    pub status: Option<String>,
}

#[derive(sqlx::FromRow)]
struct ReminderRow {
    id: Uuid,
    document_id: Uuid,
    number: Option<String>,
    client_name: String,
    level: i32,
    status: String,
    outstanding_cents: i64,
    days_overdue: i32,
    prepared_at: String,
    decided_at: Option<String>,
    decided_by: Option<Uuid>,
    mail_id: Option<Uuid>,
}

impl ReminderRow {
    fn view(self) -> ReminderView {
        let outstanding = Money::from_cents(self.outstanding_cents, Currency::Eur);
        ReminderView {
            id: self.id,
            document_id: self.document_id,
            number: self.number.unwrap_or_default(),
            client_name: self.client_name,
            level: self.level,
            status: self.status,
            outstanding: outstanding.to_plain_string(),
            days_overdue: self.days_overdue,
            prepared_at: self.prepared_at,
            decided_at: self.decided_at,
            decided_by: self.decided_by,
            mail_id: self.mail_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    pub outstanding: Money,
    pub days_overdue: i64,
}

pub fn check_status(status: Option<&str>) -> AppResult<()> {
    match status {
        Some(text) if !STATUSES.contains(&text) => Err(AppError::BadRequest {
            code: INVALID_STATUS,
            message: format!("Unknown reminder status: {text}"),
        }),
        _ => Ok(()),
    }
}

pub async fn today(conn: &mut PgConnection) -> AppResult<Date> {
    let text: String = sqlx::query_scalar(
        "SELECT to_char((now() AT TIME ZONE 'Europe/Amsterdam')::date, 'YYYY-MM-DD')",
    )
    .fetch_one(conn)
    .await
    .map_err(DbError::from)?;
    parse_date(&text).ok_or_else(|| AppError::Internal(format!("unsupported date {text}")))
}

pub async fn standing(conn: &mut PgConnection, document: &Document) -> AppResult<Standing> {
    let due = amounts_due(&mut *conn, &[document.id]).await?;
    let due = due
        .get(&document.id)
        .copied()
        .unwrap_or(Money::zero(Currency::Eur));
    let paid: i64 = sqlx::query_scalar(
        "SELECT COALESCE(round(SUM(amount) * 100), 0)::bigint FROM payments \
         WHERE voided_at IS NULL AND document_id = $1",
    )
    .bind(document.id)
    .fetch_one(&mut *conn)
    .await
    .map_err(DbError::from)?;
    let paid = Money::from_cents(paid, Currency::Eur);
    let due_date = document.due_date.as_deref().and_then(parse_date);
    let summary = summarize(due, paid, due_date, today(conn).await?);
    Ok(Standing {
        outstanding: Money::from_cents(due.cents().saturating_sub(paid.cents()), Currency::Eur),
        days_overdue: summary.days_overdue,
    })
}

pub async fn reminder_view(conn: &mut PgConnection, id: Uuid) -> AppResult<ReminderView> {
    let sql = format!("SELECT {COLUMNS} {FROM} WHERE r.id = $1");
    let row: Option<ReminderRow> = sqlx::query_as(&sql)
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(DbError::from)?;
    row.map(ReminderRow::view).ok_or(AppError::NotFound)
}

pub async fn list_reminders(
    db: &Db,
    tenant: TenantId,
    query: ReminderQuery,
) -> AppResult<Vec<ReminderView>> {
    check_status(query.status.as_deref())?;
    let mut tx = db.tenant_tx(tenant).await?;
    let sql = format!(
        "SELECT {COLUMNS} {FROM} WHERE ($1::text IS NULL OR r.status = $1) ORDER BY r.seq DESC"
    );
    let rows: Vec<ReminderRow> = sqlx::query_as(&sql)
        .bind(query.status)
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(rows.into_iter().map(ReminderRow::view).collect())
}

pub async fn document_reminders(
    db: &Db,
    tenant: TenantId,
    document_id: Uuid,
) -> AppResult<Vec<ReminderView>> {
    let mut tx = db.tenant_tx(tenant).await?;
    let known: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM documents WHERE id = $1)")
        .bind(document_id)
        .fetch_one(tx.conn())
        .await
        .map_err(DbError::from)?;
    if !known {
        return Err(AppError::NotFound);
    }
    let sql = format!("SELECT {COLUMNS} {FROM} WHERE r.document_id = $1 ORDER BY r.seq DESC");
    let rows: Vec<ReminderRow> = sqlx::query_as(&sql)
        .bind(document_id)
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(rows.into_iter().map(ReminderRow::view).collect())
}
