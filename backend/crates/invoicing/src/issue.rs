use commands::{Command, CommandCtx, DomainEvent, SubjectType, after_state, topics};
use db::DbError;
use documents::{
    Document, DocumentKind, DocumentStatus, claim, freeze, invalid_transition, load_document,
};
use kernel::codes::NUMBER_TAKEN;
use kernel::{AppError, AppResult, Permission};
use numbering::{allocate, lock_series};
use org::{load_profile, missing_for_invoicing, missing_for_quotes};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::credit_check::{check_credit, ensure_credit_date};
use crate::rules::{blocking, ensure_chronological, problems, resolve_date};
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
    pub(crate) kind: DocumentKind,
    pub(crate) status: DocumentStatus,
    pub(crate) valid_days: Option<i32>,
}

pub const INVOICE_NUMBER_KEY: &str = "documents_invoice_number_key";
pub const INVOICE_KINDS: [DocumentKind; 2] = [DocumentKind::Invoice, DocumentKind::CreditNote];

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

pub fn accepted(planned: DocumentKind, stored: DocumentKind) -> Option<DocumentKind> {
    let kinds = if planned == DocumentKind::Invoice {
        &INVOICE_KINDS[..]
    } else {
        std::slice::from_ref(&planned)
    };
    kinds.iter().copied().find(|kind| *kind == stored)
}

pub fn number_taken() -> AppError {
    AppError::Conflict {
        code: NUMBER_TAKEN,
        message: "This document number is already in use".into(),
    }
}

pub fn taken_or(constraint: Option<&str>, error: DbError) -> AppError {
    if constraint == Some(INVOICE_NUMBER_KEY) {
        number_taken()
    } else {
        error.into()
    }
}

fn number_error(error: sqlx::Error) -> AppError {
    let constraint = match &error {
        sqlx::Error::Database(database) => database.constraint().map(String::from),
        _ => None,
    };
    taken_or(constraint.as_deref(), DbError::from(error))
}

pub(crate) async fn issue(ctx: &mut CommandCtx<'_>, plan: Issue<'_>) -> AppResult<Document> {
    let tenant = ctx.tenant();
    let conn = ctx.conn();
    claim(&mut *conn, plan.id, plan.expected_version).await?;
    let document = load_document(&mut *conn, plan.id).await?;
    let kind = accepted(plan.kind, document.kind).ok_or_else(invalid_transition)?;
    let date = resolve_date(&mut *conn, plan.issue_date).await?;
    lock_series(&mut *conn, tenant, kind).await?;
    if kind == DocumentKind::CreditNote {
        ensure_credit_date(&document, &date)?;
    }
    ensure_chronological(&mut *conn, tenant, kind, &date).await?;
    let client = load_client(&mut *conn, document.client_id).await?;
    let profile = load_profile(&mut *conn).await?;
    let missing = if kind == DocumentKind::Quote {
        missing_for_quotes(&profile)
    } else {
        missing_for_invoicing(&profile)
    };
    blocking(problems(&document, client.archived, &missing, kind))?;
    let (seller, buyer) = if kind == DocumentKind::CreditNote {
        let invoice = check_credit(&mut *conn, &document).await?;
        (to_json(&invoice.seller)?, to_json(&invoice.buyer)?)
    } else {
        (to_json(&seller(&profile))?, to_json(&buyer(&client))?)
    };
    let frozen = freeze(&mut *conn, plan.id).await?;
    let number = allocate(&mut *conn, tenant, kind, &date).await?;
    sqlx::query(
        "UPDATE documents SET status = $2, number = $3, issue_date = $4::date, \
         due_date = CASE WHEN $5 THEN $4::date + \
         (SELECT payment_term_days FROM clients WHERE clients.id = documents.client_id) END, \
         valid_until = $4::date + $6, issued_at = now(), \
         seller = $7::jsonb, buyer = $8::jsonb, frozen_totals = $9 WHERE id = $1",
    )
    .bind(plan.id)
    .bind(plan.status.as_str())
    .bind(&number)
    .bind(&date)
    .bind(kind == DocumentKind::Invoice)
    .bind(plan.valid_days)
    .bind(seller)
    .bind(buyer)
    .bind(frozen)
    .execute(&mut *conn)
    .await
    .map_err(number_error)?;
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
            kind: DocumentKind::Invoice,
            status: DocumentStatus::Issued,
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
        assert_eq!(
            accepted(DocumentKind::Invoice, DocumentKind::Invoice),
            Some(DocumentKind::Invoice)
        );
        assert_eq!(
            accepted(DocumentKind::Invoice, DocumentKind::CreditNote),
            Some(DocumentKind::CreditNote)
        );
        assert_eq!(accepted(DocumentKind::Invoice, DocumentKind::Quote), None);
        assert_eq!(
            accepted(DocumentKind::Quote, DocumentKind::Quote),
            Some(DocumentKind::Quote)
        );
        assert_eq!(accepted(DocumentKind::Quote, DocumentKind::Invoice), None);
        assert_eq!(
            accepted(DocumentKind::Quote, DocumentKind::CreditNote),
            None
        );
        assert_eq!(
            accepted(DocumentKind::CreditNote, DocumentKind::CreditNote),
            Some(DocumentKind::CreditNote)
        );
        assert_eq!(
            accepted(DocumentKind::CreditNote, DocumentKind::Invoice),
            None
        );
    }

    #[test]
    fn only_the_shared_number_index_means_number_taken() {
        let duplicate = || DbError::UniqueViolation("duplicate".into());
        assert_eq!(
            taken_or(Some(INVOICE_NUMBER_KEY), duplicate()),
            number_taken()
        );
        assert_eq!(
            taken_or(Some("documents_number_key"), duplicate()).code(),
            "conflict"
        );
        assert_eq!(taken_or(None, duplicate()).code(), "conflict");
        assert_eq!(number_taken().code(), "number_taken");
        assert_eq!(number_taken().status_code(), 409);
        assert_eq!(INVOICE_NUMBER_KEY, "documents_invoice_number_key");
    }
}
