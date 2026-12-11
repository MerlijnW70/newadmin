use commands::topics::INBOX_DOCUMENT_RECEIVED;
use db::{Db, DbError};
use kernel::TenantId;
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use sqlx::types::{Json, Uuid};

use crate::ubl_read::{ReadDocument, ReadLine};

pub const PEPPOL: &str = "peppol";
pub const RECEIVED: &str = "received";
pub const INVALID: &str = "invalid";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arrival<'a> {
    Read {
        document: &'a ReadDocument,
        failures: Vec<&'static str>,
    },
    Invalid {
        code: &'static str,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewInboxDocument<'a> {
    pub source: &'static str,
    pub external_id: &'a str,
    pub raw: &'a str,
    pub arrival: Arrival<'a>,
}

const INSERT_SQL: &str = "INSERT INTO inbox_documents (tenant_id, source, external_id, raw, \
     raw_sha256, status, error_code, check_failures, kind, number, issue_date, due_date, \
     currency, supplier_name, supplier_vat, supplier_coc, sender_scheme, sender_value, \
     payee_iban, tax_exclusive_cents, tax_cents, tax_inclusive_cents, payable_cents, lines) \
     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11::date, $12::date, $13, $14, $15, \
     $16, $17, $18, $19, $20, $21, $22, $23, $24) \
     ON CONFLICT (tenant_id, source, external_id) DO NOTHING RETURNING id";

pub fn sha256(raw: &str) -> Vec<u8> {
    Sha256::digest(raw.as_bytes()).to_vec()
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
}

fn columns<'a>(arrival: &'a Arrival<'_>) -> Columns<'a> {
    match arrival {
        Arrival::Invalid { code } => Columns {
            status: INVALID,
            error_code: Some(*code),
            ..Columns::default()
        },
        Arrival::Read { document, failures } => Columns {
            status: RECEIVED,
            error_code: None,
            failures: failures.clone(),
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

async fn insert(
    conn: &mut PgConnection,
    tenant: TenantId,
    new: &NewInboxDocument<'_>,
) -> Result<Option<Uuid>, DbError> {
    let columns = columns(&new.arrival);
    let query = sqlx::query_scalar(INSERT_SQL)
        .bind(tenant.as_uuid())
        .bind(new.source)
        .bind(new.external_id)
        .bind(new.raw)
        .bind(sha256(new.raw))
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
    let stored = query.bind(Json(columns.lines)).fetch_optional(conn).await?;
    Ok(stored)
}

pub async fn store(
    conn: &mut PgConnection,
    tenant: TenantId,
    new: &NewInboxDocument<'_>,
) -> Result<Option<Uuid>, DbError> {
    let Some(id) = insert(&mut *conn, tenant, new).await? else {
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
