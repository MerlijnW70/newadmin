use clients::{Purpose, recipients};
use db::{Db, DbError};
use documents::{Document, DocumentKind, load_document};
use einvoice::parties::buyer_endpoint;
use invoicing::snapshot::parties_for;
use kernel::format::inconsistent;
use kernel::{AppError, AppResult, TenantId};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::send::sendable;
use crate::templates::{Fill, draft};

pub const QUEUED: &str = "queued";
pub const SENT: &str = "sent";
pub const FAILED: &str = "failed";

const COLUMNS: &str = "id, document_id, to_addresses, cc_addresses, subject, ai_drafted, status, \
     message_id, error_code, attempts, \
     to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS created_at, \
     to_char(sent_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS sent_at";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct MailAttachmentView {
    pub file_name: String,
    pub content_type: String,
    pub size: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MailView {
    pub id: Uuid,
    pub document_id: Uuid,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub ai_drafted: bool,
    pub attachments: Vec<MailAttachmentView>,
    pub status: String,
    pub message_id: Option<String>,
    pub error_code: Option<String>,
    pub attempts: i32,
    #[schema(format = DateTime)]
    pub created_at: String,
    #[schema(format = DateTime)]
    pub sent_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MailDraft {
    pub to: Vec<String>,
    pub subject: String,
    pub body: String,
    pub attach_pdf: bool,
    pub attach_ubl: bool,
}

#[derive(sqlx::FromRow)]
struct MailRow {
    id: Uuid,
    document_id: Uuid,
    to_addresses: Vec<String>,
    cc_addresses: Vec<String>,
    subject: String,
    ai_drafted: bool,
    status: String,
    message_id: Option<String>,
    error_code: Option<String>,
    attempts: i32,
    created_at: String,
    sent_at: Option<String>,
}

#[derive(sqlx::FromRow)]
struct AttachmentRow {
    mail_id: Uuid,
    file_name: String,
    content_type: String,
    size: i64,
}

fn view(row: MailRow, attachments: &[AttachmentRow]) -> MailView {
    let attachments = attachments
        .iter()
        .filter(|attachment| attachment.mail_id == row.id)
        .map(|attachment| MailAttachmentView {
            file_name: attachment.file_name.clone(),
            content_type: attachment.content_type.clone(),
            size: attachment.size,
        })
        .collect();
    MailView {
        id: row.id,
        document_id: row.document_id,
        to: row.to_addresses,
        cc: row.cc_addresses,
        subject: row.subject,
        ai_drafted: row.ai_drafted,
        attachments,
        status: row.status,
        message_id: row.message_id,
        error_code: row.error_code,
        attempts: row.attempts,
        created_at: row.created_at,
        sent_at: row.sent_at,
    }
}

async fn views(conn: &mut PgConnection, rows: Vec<MailRow>) -> AppResult<Vec<MailView>> {
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let attachments: Vec<AttachmentRow> = sqlx::query_as(
        "SELECT mail_id, file_name, content_type, octet_length(bytes)::bigint AS size \
         FROM mail_attachments WHERE mail_id = ANY($1) ORDER BY content_type, file_name",
    )
    .bind(&ids)
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    Ok(rows
        .into_iter()
        .map(|row| view(row, &attachments))
        .collect())
}

pub async fn mail_view(conn: &mut PgConnection, id: Uuid) -> AppResult<MailView> {
    let sql = format!("SELECT {COLUMNS} FROM mail_messages WHERE id = $1");
    let rows: Vec<MailRow> = sqlx::query_as(&sql)
        .bind(id)
        .fetch_all(&mut *conn)
        .await
        .map_err(DbError::from)?;
    let found = views(conn, rows).await?;
    found.into_iter().next().ok_or(AppError::NotFound)
}

pub async fn document_mail(conn: &mut PgConnection, document_id: Uuid) -> AppResult<Vec<MailView>> {
    let known: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM documents WHERE id = $1)")
        .bind(document_id)
        .fetch_one(&mut *conn)
        .await
        .map_err(DbError::from)?;
    if !known {
        return Err(AppError::NotFound);
    }
    let sql = format!(
        "SELECT {COLUMNS} FROM mail_messages WHERE document_id = $1 \
         ORDER BY seq DESC"
    );
    let rows = sqlx::query_as(&sql)
        .bind(document_id)
        .fetch_all(&mut *conn)
        .await
        .map_err(DbError::from)?;
    views(conn, rows).await
}

pub async fn list_mail(db: &Db, tenant: TenantId, document_id: Uuid) -> AppResult<Vec<MailView>> {
    let mut tx = db.tenant_tx(tenant).await?;
    let rows = document_mail(tx.conn(), document_id).await?;
    tx.commit().await?;
    Ok(rows)
}

pub fn purpose(kind: DocumentKind) -> Purpose {
    match kind {
        DocumentKind::Quote => Purpose::Quote,
        DocumentKind::Invoice | DocumentKind::CreditNote => Purpose::Invoice,
    }
}

pub async fn draft_for(conn: &mut PgConnection, document: &Document) -> AppResult<MailDraft> {
    sendable(document)?;
    let (seller, buyer) = parties_for(&mut *conn, document).await?;
    let to = recipients(conn, document.client_id, purpose(document.kind)).await?;
    let fill = Fill {
        kind: document.kind,
        number: document
            .number
            .as_deref()
            .ok_or_else(|| inconsistent("number"))?,
        organization: &seller.legal_name,
        client: &buyer.name,
        total: &document.totals.payable,
        due_date: document.due_date.as_deref(),
        valid_until: document.valid_until.as_deref(),
    };
    let text = draft(&fill, document.locale)?;
    Ok(MailDraft {
        to,
        subject: text.subject,
        body: text.body,
        attach_pdf: true,
        attach_ubl: document.kind != DocumentKind::Quote && buyer_endpoint(&buyer).is_some(),
    })
}

pub async fn mail_draft(db: &Db, tenant: TenantId, document_id: Uuid) -> AppResult<MailDraft> {
    let mut tx = db.tenant_tx(tenant).await?;
    let document = load_document(tx.conn(), document_id).await?;
    let found = draft_for(tx.conn(), &document).await?;
    tx.commit().await?;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_use_quote_recipients_and_the_rest_invoice_recipients() {
        assert_eq!(purpose(DocumentKind::Quote), Purpose::Quote);
        assert_eq!(purpose(DocumentKind::Invoice), Purpose::Invoice);
        assert_eq!(purpose(DocumentKind::CreditNote), Purpose::Invoice);
    }
}
