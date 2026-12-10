use commands::{Command, CommandCtx};
use db::DbError;
use documents::{Document, claim, invalid_transition, load_document};
use kernel::{AppError, AppResult, Permission};
use numbering::{Kind, allocate};
use org::{load_profile, missing_for_invoicing, missing_for_quotes};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::types::Uuid;

use crate::rules::{blocking, ensure_chronological, problems, resolve_date};
use crate::snapshot::{buyer, load_client, seller};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueInvoice {
    pub id: Uuid,
    pub expected_version: i32,
    pub issue_date: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Issue<'a> {
    pub(crate) id: Uuid,
    pub(crate) expected_version: i32,
    pub(crate) issue_date: Option<&'a str>,
    pub(crate) kind: Kind,
    pub(crate) status: &'static str,
    pub(crate) valid_days: Option<i32>,
}

fn to_json<T: Serialize>(value: &T) -> AppResult<String> {
    serde_json::to_string(value).map_err(|error| AppError::Internal(error.to_string()))
}

pub(crate) fn issued_output(document: &Document) -> Option<Value> {
    Some(json!({ "number": document.number, "issue_date": document.issue_date }))
}

pub(crate) async fn issue(ctx: &mut CommandCtx<'_>, plan: Issue<'_>) -> AppResult<Document> {
    let tenant = ctx.tenant();
    let conn = ctx.conn();
    claim(&mut *conn, plan.id, plan.expected_version).await?;
    let document = load_document(&mut *conn, plan.id).await?;
    if document.kind != plan.kind.as_str() {
        return Err(invalid_transition());
    }
    let date = resolve_date(&mut *conn, plan.issue_date).await?;
    ensure_chronological(&mut *conn, tenant, plan.kind, &date).await?;
    let client = load_client(&mut *conn, document.client_id).await?;
    let profile = load_profile(&mut *conn).await?;
    let invoice = plan.kind == Kind::Invoice;
    let missing = if invoice {
        missing_for_invoicing(&profile)
    } else {
        missing_for_quotes(&profile)
    };
    blocking(problems(&document, client.archived, &missing, invoice))?;
    let number = allocate(&mut *conn, tenant, plan.kind.as_str(), &date).await?;
    sqlx::query(
        "UPDATE documents SET status = $2, number = $3, issue_date = $4::date, \
         due_date = CASE WHEN $5 THEN $4::date + \
         (SELECT payment_term_days FROM clients WHERE clients.id = documents.client_id) END, \
         valid_until = $4::date + $6, issued_at = now(), \
         seller = $7::jsonb, buyer = $8::jsonb WHERE id = $1",
    )
    .bind(plan.id)
    .bind(plan.status)
    .bind(&number)
    .bind(&date)
    .bind(invoice)
    .bind(plan.valid_days)
    .bind(to_json(&seller(&profile))?)
    .bind(to_json(&buyer(&client))?)
    .execute(&mut *conn)
    .await
    .map_err(DbError::from)?;
    load_document(conn, plan.id).await
}

impl Command for IssueInvoice {
    const NAME: &'static str = "documents.issue";
    const PERMISSION: Permission = Permission::InvoicesIssue;
    type Output = Document;

    fn audit_output(output: &Document) -> Option<Value> {
        issued_output(output)
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Document> {
        let plan = Issue {
            id: self.id,
            expected_version: self.expected_version,
            issue_date: self.issue_date.as_deref(),
            kind: Kind::Invoice,
            status: "issued",
            valid_days: None,
        };
        issue(ctx, plan).await
    }
}
