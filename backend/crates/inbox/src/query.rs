use db::{Db, DbError};
use documents::query::{clamp_limit, decode_cursor, encode_cursor, invalid_cursor};
use kernel::{AppError, AppResult, TenantId};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::store::{INVALID, PENDING_EXTRACTION, RECEIVED, UPLOAD};
use crate::ubl_read::ReadLine;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum InboxStatus {
    Received,
    Invalid,
    PendingExtraction,
}

impl InboxStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            InboxStatus::Received => RECEIVED,
            InboxStatus::Invalid => INVALID,
            InboxStatus::PendingExtraction => PENDING_EXTRACTION,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, ToSchema)]
pub struct InboxQuery {
    pub status: Option<InboxStatus>,
    pub limit: Option<i64>,
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct InboxSummary {
    pub id: Uuid,
    pub source: String,
    pub content_type: Option<String>,
    pub file_name: Option<String>,
    pub size: i64,
    pub status: String,
    pub error_code: Option<String>,
    pub check_failures: Vec<String>,
    pub kind: Option<String>,
    pub number: Option<String>,
    #[schema(format = Date)]
    pub issue_date: Option<String>,
    pub currency: Option<String>,
    pub supplier_name: Option<String>,
    pub payable_cents: Option<i64>,
    pub fields_source: Option<String>,
    #[schema(format = DateTime)]
    pub received_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct InboxPage {
    pub documents: Vec<InboxSummary>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct InboxDocument {
    pub id: Uuid,
    pub source: String,
    pub content_type: Option<String>,
    pub file_name: Option<String>,
    pub size: i64,
    pub external_id: String,
    pub status: String,
    pub error_code: Option<String>,
    pub check_failures: Vec<String>,
    pub kind: Option<String>,
    pub number: Option<String>,
    #[schema(format = Date)]
    pub issue_date: Option<String>,
    #[schema(format = Date)]
    pub due_date: Option<String>,
    pub currency: Option<String>,
    pub supplier_name: Option<String>,
    pub supplier_vat: Option<String>,
    pub supplier_coc: Option<String>,
    pub sender_scheme: Option<String>,
    pub sender_value: Option<String>,
    pub payee_iban: Option<String>,
    pub tax_exclusive_cents: Option<i64>,
    pub tax_cents: Option<i64>,
    pub tax_inclusive_cents: Option<i64>,
    pub payable_cents: Option<i64>,
    pub fields_source: Option<String>,
    #[sqlx(json)]
    pub lines: Vec<ReadLine>,
    #[schema(format = DateTime)]
    pub received_at: String,
}

const FILE_COLUMNS: &str = "content_type, file_name, \
     COALESCE(octet_length(file), octet_length(raw))::bigint AS size";

const RECEIVED_AT: &str =
    "to_char(received_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS received_at";

fn summary_sql() -> String {
    format!(
        "SELECT id, source, {FILE_COLUMNS}, status, error_code, check_failures, kind, number, \
         to_char(issue_date, 'YYYY-MM-DD') AS issue_date, currency, supplier_name, \
         payable_cents, fields_source, {RECEIVED_AT} FROM inbox_documents \
         WHERE ($1::text IS NULL OR status = $1) \
         AND ($2::uuid IS NULL OR (received_at, id) < \
         (SELECT prev.received_at, prev.id FROM inbox_documents prev WHERE prev.id = $2)) \
         ORDER BY received_at DESC, id DESC LIMIT $3"
    )
}

fn document_sql() -> String {
    format!(
        "SELECT id, source, {FILE_COLUMNS}, external_id, status, error_code, check_failures, kind, number, \
         to_char(issue_date, 'YYYY-MM-DD') AS issue_date, \
         to_char(due_date, 'YYYY-MM-DD') AS due_date, currency, supplier_name, supplier_vat, \
         supplier_coc, sender_scheme, sender_value, payee_iban, tax_exclusive_cents, \
         tax_cents, tax_inclusive_cents, payable_cents, fields_source, lines, {RECEIVED_AT} \
         FROM inbox_documents WHERE id = $1"
    )
}

pub(crate) async fn known(conn: &mut PgConnection, id: Uuid) -> AppResult<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM inbox_documents WHERE id = $1)";
    let found = sqlx::query_scalar(sql)
        .bind(id)
        .fetch_one(conn)
        .await
        .map_err(DbError::from)?;
    Ok(found)
}

pub fn page(mut documents: Vec<InboxSummary>, limit: usize) -> InboxPage {
    let mut next_cursor = None;
    if documents.len() > limit {
        documents.truncate(limit);
        next_cursor = documents.last().map(|row| encode_cursor(row.id));
    }
    InboxPage {
        documents,
        next_cursor,
    }
}

pub async fn list_inbox(db: &Db, tenant: TenantId, query: InboxQuery) -> AppResult<InboxPage> {
    let after = query.cursor.as_deref().map(decode_cursor).transpose()?;
    let limit = clamp_limit(query.limit);
    let mut tx = db.tenant_tx(tenant).await?;
    if let Some(after) = after
        && !known(tx.conn(), after).await?
    {
        return Err(invalid_cursor());
    }
    let rows: Vec<InboxSummary> = sqlx::query_as(&summary_sql())
        .bind(query.status.map(InboxStatus::as_str))
        .bind(after)
        .bind(limit + 1)
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(page(rows, limit as usize))
}

pub async fn fetch_document(conn: &mut PgConnection, id: Uuid) -> AppResult<InboxDocument> {
    let found: Option<InboxDocument> = sqlx::query_as(&document_sql())
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(DbError::from)?;
    found.ok_or(AppError::NotFound)
}

pub async fn get_inbox_document(db: &Db, tenant: TenantId, id: Uuid) -> AppResult<InboxDocument> {
    let mut tx = db.tenant_tx(tenant).await?;
    let found = fetch_document(tx.conn(), id).await?;
    tx.commit().await?;
    Ok(found)
}

pub async fn inbox_raw(db: &Db, tenant: TenantId, id: Uuid) -> AppResult<String> {
    let mut tx = db.tenant_tx(tenant).await?;
    let raw: Option<Option<String>> =
        sqlx::query_scalar("SELECT raw FROM inbox_documents WHERE id = $1")
            .bind(id)
            .fetch_optional(tx.conn())
            .await
            .map_err(DbError::from)?;
    tx.commit().await?;
    raw.flatten().ok_or(AppError::NotFound)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxFile {
    pub bytes: Vec<u8>,
    pub content_type: String,
    pub file_name: String,
}

type FileRow = (
    Option<String>,
    Option<Vec<u8>>,
    Option<String>,
    Option<String>,
);

const FILE_SQL: &str = "SELECT raw, file, content_type, file_name FROM inbox_documents \
     WHERE id = $1 AND source = $2";

pub async fn inbox_file(db: &Db, tenant: TenantId, id: Uuid) -> AppResult<InboxFile> {
    let mut tx = db.tenant_tx(tenant).await?;
    let found: Option<FileRow> = sqlx::query_as(FILE_SQL)
        .bind(id)
        .bind(UPLOAD)
        .fetch_optional(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    let Some((raw, file, Some(content_type), Some(file_name))) = found else {
        return Err(AppError::NotFound);
    };
    let bytes = file.or(raw.map(String::into_bytes));
    let bytes = bytes.ok_or(AppError::NotFound)?;
    Ok(InboxFile {
        bytes,
        content_type,
        file_name,
    })
}
