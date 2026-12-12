use commands::topics::INBOX_DOCUMENT_RECEIVED;
use db::{Db, DbError};
use kernel::Code;
use kernel::{TenantId, UserId};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use sqlx::types::{Json, Uuid};

use crate::ubl_read::{ReadDocument, ReadLine};

pub const PEPPOL: &str = "peppol";
pub const UPLOAD: &str = "upload";
pub const RECEIVED: &str = "received";
pub const INVALID: &str = "invalid";
pub const PENDING_EXTRACTION: &str = "pending_extraction";
pub const UBL: &str = "ubl";
pub const MANUAL: &str = "manual";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arrival<'a> {
    Read {
        document: &'a ReadDocument,
        failures: Vec<Code>,
    },
    Invalid {
        code: Code,
    },
    Pending,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewInboxDocument<'a> {
    pub source: &'static str,
    pub external_id: &'a str,
    pub raw: &'a str,
    pub arrival: Arrival<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Body<'a> {
    Text(&'a str),
    Bytes(&'a [u8]),
}

impl<'a> Body<'a> {
    pub fn bytes(self) -> &'a [u8] {
        match self {
            Body::Text(text) => text.as_bytes(),
            Body::Bytes(bytes) => bytes,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Uploaded<'a> {
    pub content_type: &'static str,
    pub file_name: &'a str,
    pub uploaded_by: UserId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxRow<'a> {
    pub source: &'static str,
    pub external_id: &'a str,
    pub body: Body<'a>,
    pub uploaded: Option<Uploaded<'a>>,
    pub arrival: &'a Arrival<'a>,
}

const INSERT_SQL: &str = "INSERT INTO inbox_documents (tenant_id, source, external_id, raw, \
     file, content_type, file_name, uploaded_by, raw_sha256, status, error_code, \
     check_failures, kind, number, issue_date, due_date, currency, supplier_name, \
     supplier_vat, supplier_coc, sender_scheme, sender_value, payee_iban, \
     tax_exclusive_cents, tax_cents, tax_inclusive_cents, payable_cents, lines, fields_source) \
     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15::date, \
     $16::date, $17, $18, $19, $20, $21, $22, $23, $24, $25, $26, $27, $28, $29) \
     ON CONFLICT (tenant_id, source, external_id) DO NOTHING RETURNING id";

pub fn sha256(raw: &str) -> Vec<u8> {
    sha256_bytes(raw.as_bytes())
}

pub fn sha256_bytes(bytes: &[u8]) -> Vec<u8> {
    Sha256::digest(bytes).to_vec()
}

#[derive(Debug, Default)]
struct Columns<'a> {
    status: &'static str,
    error_code: Option<&'static str>,
    failures: Vec<&'static str>,
    kind: Option<&'static str>,
    text: [Option<&'a str>; 10],
    amounts: [Option<i64>; 4],
    lines: &'a [ReadLine],
    fields_source: Option<&'static str>,
}

fn columns<'a>(arrival: &'a Arrival<'_>) -> Columns<'a> {
    match arrival {
        Arrival::Pending => Columns {
            status: PENDING_EXTRACTION,
            ..Columns::default()
        },
        Arrival::Invalid { code } => Columns {
            status: INVALID,
            error_code: Some(code.as_str()),
            fields_source: Some(UBL),
            ..Columns::default()
        },
        Arrival::Read { document, failures } => Columns {
            status: RECEIVED,
            error_code: None,
            fields_source: Some(UBL),
            failures: failures.iter().map(|code| code.as_str()).collect(),
            kind: Some(document.kind),
            text: [
                Some(document.number.as_str()),
                Some(document.issue_date.as_str()),
                document.due_date.as_deref(),
                Some(document.currency.as_str()),
                Some(document.supplier.name.as_str()),
                document.supplier.vat.as_deref(),
                document.supplier.coc.as_deref(),
                Some(document.supplier.endpoint.0.as_str()),
                Some(document.supplier.endpoint.1.as_str()),
                document.payee_iban.as_deref(),
            ],
            amounts: [
                Some(document.tax_exclusive_cents),
                Some(document.tax_cents),
                Some(document.tax_inclusive_cents),
                Some(document.payable_cents),
            ],
            lines: &document.lines,
        },
    }
}

pub async fn insert(
    conn: &mut PgConnection,
    tenant: TenantId,
    row: &InboxRow<'_>,
) -> Result<Option<Uuid>, DbError> {
    let columns = columns(row.arrival);
    let (raw, file) = match row.body {
        Body::Text(text) => (Some(text), None),
        Body::Bytes(bytes) => (None, Some(bytes)),
    };
    let query = sqlx::query_scalar(INSERT_SQL)
        .bind(tenant.as_uuid())
        .bind(row.source)
        .bind(row.external_id)
        .bind(raw)
        .bind(file)
        .bind(row.uploaded.map(|uploaded| uploaded.content_type))
        .bind(row.uploaded.map(|uploaded| uploaded.file_name))
        .bind(row.uploaded.map(|uploaded| uploaded.uploaded_by.as_uuid()))
        .bind(sha256_bytes(row.body.bytes()))
        .bind(columns.status)
        .bind(columns.error_code)
        .bind(&columns.failures)
        .bind(columns.kind);
    let query = columns
        .text
        .iter()
        .fold(query, |query, value| query.bind(*value));
    let query = columns
        .amounts
        .iter()
        .fold(query, |query, value| query.bind(*value));
    let stored = query
        .bind(Json(columns.lines))
        .bind(columns.fields_source)
        .fetch_optional(conn)
        .await?;
    Ok(stored)
}

pub async fn store(
    conn: &mut PgConnection,
    tenant: TenantId,
    new: &NewInboxDocument<'_>,
) -> Result<Option<Uuid>, DbError> {
    let row = InboxRow {
        source: new.source,
        external_id: new.external_id,
        body: Body::Text(new.raw),
        uploaded: None,
        arrival: &new.arrival,
    };
    let Some(id) = insert(&mut *conn, tenant, &row).await? else {
        return Ok(None);
    };
    sqlx::query("INSERT INTO outbox_events (tenant_id, topic, payload) VALUES ($1, $2, $3)")
        .bind(tenant.as_uuid())
        .bind(INBOX_DOCUMENT_RECEIVED)
        .bind(Json(json!({ "inbox_id": id })))
        .execute(conn)
        .await?;
    Ok(Some(id))
}

pub async fn receive(
    db: &Db,
    tenant: TenantId,
    new: &NewInboxDocument<'_>,
) -> Result<Option<Uuid>, DbError> {
    let mut tx = db.tenant_tx(tenant).await?;
    let stored = store(tx.conn(), tenant, new).await?;
    tx.commit().await?;
    Ok(stored)
}
