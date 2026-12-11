use commands::{Command, CommandCtx, DomainEvent, SubjectType, after_state, topics};
use db::DbError;
use documents::{
    CREDITS, Document, claim, invalid_transition, load_document, open_amount, payable_of,
};
use kernel::{AppError, AppResult, Permission};
use numbering::{Kind, allocate};
use org::{load_profile, missing_for_invoicing, missing_for_quotes};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::rules::{blocking, ensure_chronological, ensure_within, problems, resolve_date};
use crate::snapshot::{buyer, load_client, seller};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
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

pub const INVOICE_KINDS: [Kind; 2] = [Kind::Invoice, Kind::CreditNote];

pub(crate) fn document_event(
    topic: &'static str,
    document: &Document,
    payload: Value,
) -> Vec<DomainEvent> {
    vec![DomainEvent {
        topic,
        subject: Some((SubjectType::Document, document.id)),
        payload,
    }]
}

fn to_json<T: Serialize>(value: &T) -> AppResult<String> {
    serde_json::to_string(value).map_err(|error| AppError::Internal(error.to_string()))
}

pub fn accepted(planned: Kind, stored: &str) -> Option<Kind> {
    let kinds = if planned == Kind::Invoice {
        &INVOICE_KINDS[..]
    } else {
        std::slice::from_ref(&planned)
    };
    kinds.iter().copied().find(|kind| kind.as_str() == stored)
}

pub fn credited_invoice(document: &Document) -> AppResult<Uuid> {
    match &document.related {
        Some(related) if related.relation == CREDITS => Ok(related.id),
        _ => Err(AppError::Internal("credit note without its invoice".into())),
    }
}

async fn check_credit(conn: &mut PgConnection, document: &Document) -> AppResult<Document> {
    let invoice = credited_invoice(document)?;
    sqlx::query("SELECT id FROM documents WHERE id = $1 FOR UPDATE")
        .bind(invoice)
        .execute(&mut *conn)
        .await
        .map_err(DbError::from)?;
    let credit = payable_of(&mut *conn, document.id).await?;
    ensure_within(credit, open_amount(&mut *conn, invoice).await?)?;
    load_document(conn, invoice).await
}

pub(crate) async fn issue(ctx: &mut CommandCtx<'_>, plan: Issue<'_>) -> AppResult<Document> {
    let tenant = ctx.tenant();
    let conn = ctx.conn();
    claim(&mut *conn, plan.id, plan.expected_version).await?;
    let document = load_document(&mut *conn, plan.id).await?;
    let kind = accepted(plan.kind, &document.kind).ok_or_else(invalid_transition)?;
    let date = resolve_date(&mut *conn, plan.issue_date).await?;
    ensure_chronological(&mut *conn, tenant, kind, &date).await?;
    let client = load_client(&mut *conn, document.client_id).await?;
    let profile = load_profile(&mut *conn).await?;
    let missing = if kind == Kind::Quote {
        missing_for_quotes(&profile)
    } else {
        missing_for_invoicing(&profile)
    };
    blocking(problems(&document, client.archived, &missing, kind))?;
    let (seller, buyer) = if kind == Kind::CreditNote {
        let invoice = check_credit(&mut *conn, &document).await?;
        (to_json(&invoice.seller)?, to_json(&invoice.buyer)?)
    } else {
        (to_json(&seller(&profile))?, to_json(&buyer(&client))?)
    };
    let number = allocate(&mut *conn, tenant, kind.as_str(), &date).await?;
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
    .bind(kind == Kind::Invoice)
    .bind(plan.valid_days)
    .bind(seller)
    .bind(buyer)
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
        after_state(output)
    }

    fn audit_subject(output: &Document) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Document, output.id))
    }

    fn events(output: &Document) -> Vec<DomainEvent> {
        let payload = json!({
            "document_id": output.id,
            "kind": output.kind,
            "number": output.number,
        });
        document_event(topics::DOCUMENT_ISSUED, output, payload)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invoices_issue_credit_notes_too_and_quotes_only_quotes() {
        assert_eq!(accepted(Kind::Invoice, "invoice"), Some(Kind::Invoice));
        assert_eq!(
            accepted(Kind::Invoice, "credit_note"),
            Some(Kind::CreditNote)
        );
        assert_eq!(accepted(Kind::Invoice, "quote"), None);
        assert_eq!(accepted(Kind::Quote, "quote"), Some(Kind::Quote));
        assert_eq!(accepted(Kind::Quote, "invoice"), None);
        assert_eq!(accepted(Kind::Quote, "credit_note"), None);
        assert_eq!(
            accepted(Kind::CreditNote, "credit_note"),
            Some(Kind::CreditNote)
        );
        assert_eq!(accepted(Kind::CreditNote, "invoice"), None);
    }
}
