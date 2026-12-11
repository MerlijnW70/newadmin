use commands::{Command, CommandCtx, SubjectType, after_state};
use db::DbError;
use documents::{CREDIT_NOTE, CREDITS, Document, INVOICE, ISSUED, load_document};
use kernel::{AppResult, Permission};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::copy::{Lines, check_source, copy_header, copy_lines};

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

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Document> {
        let conn = ctx.conn();
        check_source(&mut *conn, self.id, self.expected_version, INVOICE, ISSUED).await?;
        let note = copy_header(&mut *conn, self.id, CREDIT_NOTE, CREDITS)
            .await
            .map_err(DbError::from)?;
        copy_lines(&mut *conn, self.id, note, Lines::Negated).await?;
        load_document(conn, note).await
    }
}
