use std::sync::LazyLock;

use db::{Db, DbError};
use kernel::{AppError, AppResult, TenantId};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::participant::PREFIX;

pub const QUEUED: &str = "queued";
pub const SENT: &str = "sent";
pub const FAILED: &str = "failed";
pub const NOT_REGISTERED: &str = "not_registered";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct Transmission {
    pub id: Uuid,
    pub document_id: Uuid,
    pub receiver: String,
    pub document_type: String,
    pub status: String,
    pub message_id: Option<String>,
    pub error_code: Option<String>,
    pub attempts: i32,
    #[schema(format = DateTime)]
    pub created_at: String,
    #[schema(format = DateTime)]
    pub sent_at: Option<String>,
}

pub static COLUMNS: LazyLock<String> = LazyLock::new(|| {
    format!(
        "id, document_id, '{PREFIX}' || receiver_scheme || ':' || receiver_value AS receiver, \
         document_type, status, message_id, error_code, attempts, \
         to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') \
         AS created_at, \
         to_char(sent_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS sent_at"
    )
});

pub async fn document_transmissions(
    conn: &mut PgConnection,
    document_id: Uuid,
) -> AppResult<Vec<Transmission>> {
    let known: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM documents WHERE id = $1)")
        .bind(document_id)
        .fetch_one(&mut *conn)
        .await
        .map_err(DbError::from)?;
    if !known {
        return Err(AppError::NotFound);
    }
    let sql = format!(
        "SELECT {} FROM peppol_transmissions WHERE document_id = $1 \
         ORDER BY created_at DESC, id DESC",
        *COLUMNS
    );
    let rows = sqlx::query_as(&sql)
        .bind(document_id)
        .fetch_all(conn)
        .await
        .map_err(DbError::from)?;
    Ok(rows)
}

pub async fn list_transmissions(
    db: &Db,
    tenant: TenantId,
    document_id: Uuid,
) -> AppResult<Vec<Transmission>> {
    let mut tx = db.tenant_tx(tenant).await?;
    let rows = document_transmissions(tx.conn(), document_id).await?;
    tx.commit().await?;
    Ok(rows)
}
