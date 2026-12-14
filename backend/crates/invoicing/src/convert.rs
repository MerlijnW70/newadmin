use commands::{Command, CommandCtx, DomainEvent, SubjectType, after_state, topics};
use db::DbError;
use documents::{Document, DocumentKind, DocumentRelation, DocumentStatus, load_document};
use kernel::{AppError, AppResult, Permission};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::choice::{QuantityChoice, choose, tiered_lines};
use crate::codes::{ALREADY_CONVERTED, UNKNOWN_LINE};
use crate::copy::{Lines, check_source, copy_header, copy_lines};
use crate::issue::document_event;

pub const CONVERTED_ONCE: &str = "documents_converted_once_key";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ConvertQuote {
    pub id: Uuid,
    pub expected_version: i32,
    pub include_optional: Option<Vec<Uuid>>,
    pub quantities: Option<Vec<QuantityChoice>>,
}

pub fn already_converted() -> AppError {
    AppError::Conflict {
        code: ALREADY_CONVERTED,
        message: "The quote was already converted to an invoice".into(),
    }
}

pub fn unknown_line() -> AppError {
    AppError::invalid(
        "include_optional",
        UNKNOWN_LINE,
        "Only optional lines of this quote can be included",
    )
}

pub fn ensure_optional(chosen: &[Uuid], optional: &[Uuid]) -> AppResult<()> {
    if chosen.iter().all(|id| optional.contains(id)) {
        Ok(())
    } else {
        Err(unknown_line())
    }
}

pub fn converted_once(constraint: Option<&str>, error: DbError) -> AppError {
    if constraint == Some(CONVERTED_ONCE) {
        already_converted()
    } else {
        error.into()
    }
}

fn insert_error(error: sqlx::Error) -> AppError {
    let constraint = match &error {
        sqlx::Error::Database(database) => database.constraint().map(String::from),
        _ => None,
    };
    converted_once(constraint.as_deref(), DbError::from(error))
}

async fn optional_lines(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<Uuid>> {
    let ids =
        sqlx::query_scalar("SELECT id FROM document_lines WHERE document_id = $1 AND optional")
            .bind(id)
            .fetch_all(conn)
            .await
            .map_err(DbError::from)?;
    Ok(ids)
}

impl Command for ConvertQuote {
    const NAME: &'static str = "documents.convert_quote";
    const PERMISSION: Permission = Permission::DocumentsWrite;
    type Output = Document;

    fn audit_output(output: &Document) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Document) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Document, output.id))
    }

    fn events(output: &Document) -> Vec<DomainEvent> {
        let payload = json!({
            "quote_id": output.related.as_ref().map(|related| related.id),
            "invoice_id": output.id,
        });
        document_event(topics::QUOTE_CONVERTED, output, payload)
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Document> {
        let conn = ctx.conn();
        let (quote, accepted) = (DocumentKind::Quote, DocumentStatus::Accepted);
        check_source(&mut *conn, self.id, self.expected_version, quote, accepted).await?;
        let chosen = self.include_optional.unwrap_or_default();
        ensure_optional(&chosen, &optional_lines(&mut *conn, self.id).await?)?;
        let choices = self.quantities.unwrap_or_default();
        let quantities = choose(&choices, &tiered_lines(&mut *conn, self.id).await?)?;
        let invoice = copy_header(
            &mut *conn,
            self.id,
            DocumentKind::Invoice,
            DocumentRelation::ConvertedFrom,
        )
        .await
        .map_err(insert_error)?;
        let lines = Lines::Chosen(&chosen, &quantities);
        copy_lines(&mut *conn, self.id, invoice, lines).await?;
        load_document(conn, invoice).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_optional_lines_of_the_quote_can_be_chosen() {
        let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        assert_eq!(ensure_optional(&[], &[]), Ok(()));
        assert_eq!(ensure_optional(&[b], &[b, c]), Ok(()));
        assert_eq!(ensure_optional(&[c, b, c], &[b, c]), Ok(()));
        assert_eq!(ensure_optional(&[a], &[b, c]), Err(unknown_line()));
        assert_eq!(ensure_optional(&[b, a], &[b, c]), Err(unknown_line()));
        let AppError::Validation { fields } = unknown_line() else {
            unreachable!()
        };
        let found: Vec<_> = fields
            .iter()
            .map(|f| (f.field.as_str(), f.code.as_str()))
            .collect();
        assert_eq!(found, [("include_optional", "unknown_line")]);
    }

    #[test]
    fn the_unique_index_means_already_converted() {
        let duplicate = || DbError::UniqueViolation("duplicate".into());
        assert_eq!(
            converted_once(Some(CONVERTED_ONCE), duplicate()),
            already_converted()
        );
        assert_eq!(
            converted_once(Some("documents_number_key"), duplicate()).code(),
            "conflict"
        );
        assert_eq!(converted_once(None, duplicate()).code(), "conflict");
        assert_eq!(already_converted().code(), "already_converted");
        assert_eq!(already_converted().status_code(), 409);
    }
}
