use commands::{Command, CommandCtx, DomainEvent, SubjectType, after_state, topics};
use db::DbError;
use documents::{Document, DocumentKind, DocumentRelation, DocumentStatus, load_document};
use kernel::{AppResult, Permission};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::copy::{Lines, check_source, copy_header, copy_lines};
use crate::issue::document_event;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreditInvoice {
    pub id: Uuid,
    pub expected_version: i32,
}

impl Command for CreditInvoice {
    const NAME: &'static str = "documents.credit_invoice";
    const PERMISSION: Permission = Permission::InvoicesIssue;
    type Output = Document;

    fn audit_output(output: &Document) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Document) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Document, output.id))
    }

    fn events(output: &Document) -> Vec<DomainEvent> {
        let invoice = output.related.as_ref();
        let payload = json!({
            "credit_note_id": output.id,
            "invoice_id": invoice.map(|related| related.id),
            "invoice_number": invoice.and_then(|related| related.number.as_deref()),
        });
        document_event(topics::DOCUMENT_CREDITED, output, payload)
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Document> {
        let conn = ctx.conn();
        let (invoice, issued) = (DocumentKind::Invoice, DocumentStatus::Issued);
        check_source(&mut *conn, self.id, self.expected_version, invoice, issued).await?;
        let (kind, relation) = (DocumentKind::CreditNote, DocumentRelation::Credits);
        let note = copy_header(&mut *conn, self.id, kind, relation)
            .await
            .map_err(DbError::from)?;
        copy_lines(&mut *conn, self.id, note, Lines::Negated).await?;
        load_document(conn, note).await
    }
}
