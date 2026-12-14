use commands::{Command, CommandCtx, DomainEvent, SubjectType, after_state, topics};
use db::DbError;
use documents::{Document, DocumentKind, DocumentStatus, claim_status, load_document};
use kernel::{AppResult, Permission};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::issue::{Issue, document_event, issue};
use crate::rules::valid_days;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SendQuote {
    pub id: Uuid,
    pub expected_version: i32,
    pub issue_date: Option<String>,
    pub valid_days: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AcceptQuote {
    pub id: Uuid,
    pub expected_version: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DeclineQuote {
    pub id: Uuid,
    pub expected_version: i32,
}

impl Command for SendQuote {
    const NAME: &'static str = "documents.send_quote";
    const PERMISSION: Permission = Permission::DocumentsWrite;
    type Output = Document;

    fn audit_output(output: &Document) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Document) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Document, output.id))
    }

    fn events(output: &Document) -> Vec<DomainEvent> {
        quote_event(topics::QUOTE_SENT, output)
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Document> {
        let plan = Issue {
            id: self.id,
            expected_version: self.expected_version,
            issue_date: self.issue_date.as_deref(),
            kind: DocumentKind::Quote,
            status: DocumentStatus::Sent,
            valid_days: Some(valid_days(self.valid_days)?),
        };
        issue(ctx, plan).await
    }
}

fn quote_event(topic: &'static str, quote: &Document) -> Vec<DomainEvent> {
    let payload = json!({ "document_id": quote.id, "number": quote.number });
    document_event(topic, quote, payload)
}

async fn decide(
    conn: &mut PgConnection,
    id: Uuid,
    expected_version: i32,
    status: DocumentStatus,
) -> AppResult<Document> {
    claim_status(&mut *conn, id, expected_version, DocumentStatus::Sent).await?;
    sqlx::query("UPDATE documents SET status = $2 WHERE id = $1")
        .bind(id)
        .bind(status.as_str())
        .execute(&mut *conn)
        .await
        .map_err(DbError::from)?;
    load_document(conn, id).await
}

impl Command for AcceptQuote {
    const NAME: &'static str = "documents.accept_quote";
    const PERMISSION: Permission = Permission::DocumentsWrite;
    type Output = Document;

    fn audit_output(output: &Document) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Document) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Document, output.id))
    }

    fn events(output: &Document) -> Vec<DomainEvent> {
        quote_event(topics::QUOTE_ACCEPTED, output)
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Document> {
        decide(
            ctx.conn(),
            self.id,
            self.expected_version,
            DocumentStatus::Accepted,
        )
        .await
    }
}

impl Command for DeclineQuote {
    const NAME: &'static str = "documents.decline_quote";
    const PERMISSION: Permission = Permission::DocumentsWrite;
    type Output = Document;

    fn audit_output(output: &Document) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Document) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Document, output.id))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Document> {
        decide(
            ctx.conn(),
            self.id,
            self.expected_version,
            DocumentStatus::Declined,
        )
        .await
    }
}
