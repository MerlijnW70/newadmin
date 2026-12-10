use commands::{Command, CommandCtx};
use db::DbError;
use kernel::{AppError, AppResult, Locale, Permission};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::model::{ClientInfo, ResolvedHeader};
use crate::model::{Document, HeaderInput};
use crate::validate::{normalize_header, validate_header};
use crate::view::load_document;

pub const DRAFT: &str = "draft";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateDocument {
    pub kind: String,
    pub header: HeaderInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateHeader {
    pub id: Uuid,
    pub expected_version: i32,
    pub header: HeaderInput,
}

pub fn stale_version() -> AppError {
    AppError::Conflict {
        code: "stale_version",
        message: "The document was changed by someone else".into(),
    }
}

pub fn not_editable() -> AppError {
    AppError::Conflict {
        code: "not_editable",
        message: "The document is no longer a draft".into(),
    }
}

pub(crate) fn normalized_header(input: &HeaderInput) -> Value {
    match normalize_header(input) {
        Ok(valid) => json!(valid),
        Err(_) => json!(input),
    }
}

pub fn invalid_transition() -> AppError {
    AppError::Conflict {
        code: "invalid_transition",
        message: "The document cannot make this change in its current status".into(),
    }
}

fn refusal(
    stored: Option<(i32, String)>,
    expected: i32,
    required: &str,
    wrong_status: fn() -> AppError,
) -> AppError {
    match stored {
        None => AppError::NotFound,
        Some((version, _)) if version != expected => stale_version(),
        Some((_, status)) if status != required => wrong_status(),
        Some(_) => stale_version(),
    }
}

async fn claim_in(
    conn: &mut PgConnection,
    id: Uuid,
    expected: i32,
    required: &str,
    wrong_status: fn() -> AppError,
) -> AppResult<()> {
    let claimed: Option<i32> = sqlx::query_scalar(
        "UPDATE documents SET version = version + 1, updated_at = now() \
         WHERE id = $1 AND version = $2 AND status = $3 RETURNING version",
    )
    .bind(id)
    .bind(expected)
    .bind(required)
    .fetch_optional(&mut *conn)
    .await
    .map_err(DbError::from)?;
    if claimed.is_some() {
        return Ok(());
    }
    let stored = sqlx::query_as("SELECT version, status FROM documents WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(DbError::from)?;
    Err(refusal(stored, expected, required, wrong_status))
}

pub async fn claim(conn: &mut PgConnection, id: Uuid, expected: i32) -> AppResult<()> {
    claim_in(conn, id, expected, DRAFT, not_editable).await
}

pub async fn claim_status(
    conn: &mut PgConnection,
    id: Uuid,
    expected: i32,
    required: &str,
) -> AppResult<()> {
    claim_in(conn, id, expected, required, invalid_transition).await
}

async fn lookup_client(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<ClientInfo>> {
    let row: Option<(bool, String)> = sqlx::query_as(
        "SELECT archived_at IS NOT NULL, document_locale FROM clients WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    row.map(|(archived, locale)| {
        Ok(ClientInfo {
            archived,
            document_locale: Locale::try_from(locale)?,
        })
    })
    .transpose()
}

async fn resolve(
    conn: &mut PgConnection,
    kind: Option<&str>,
    input: &HeaderInput,
) -> AppResult<ResolvedHeader> {
    let client = lookup_client(conn, input.client_id).await?;
    validate_header(kind, input, client)
}

fn basis_points(header: &ResolvedHeader) -> Option<i64> {
    header.discount_basis_points.map(i64::from)
}

impl Command for CreateDocument {
    const NAME: &'static str = "documents.create";
    const PERMISSION: Permission = Permission::DocumentsWrite;
    type Output = Document;

    fn audit_input(&self) -> Value {
        json!({ "kind": self.kind, "header": normalized_header(&self.header) })
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Document> {
        let header = resolve(ctx.conn(), Some(&self.kind), &self.header).await?;
        let tenant = ctx.tenant();
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO documents (organization_id, kind, client_id, locale, \
             discount_basis_points, notes) VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
        )
        .bind(tenant.as_uuid())
        .bind(&self.kind)
        .bind(header.client_id)
        .bind(header.locale.as_str())
        .bind(basis_points(&header))
        .bind(&header.notes)
        .fetch_one(ctx.conn())
        .await
        .map_err(DbError::from)?;
        load_document(ctx.conn(), id).await
    }
}

impl Command for UpdateHeader {
    const NAME: &'static str = "documents.update_header";
    const PERMISSION: Permission = Permission::DocumentsWrite;
    type Output = Document;

    fn audit_input(&self) -> Value {
        json!({
            "id": self.id,
            "expected_version": self.expected_version,
            "header": normalized_header(&self.header),
        })
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Document> {
        let header = resolve(ctx.conn(), None, &self.header).await?;
        claim(ctx.conn(), self.id, self.expected_version).await?;
        sqlx::query(
            "UPDATE documents SET client_id = $2, locale = $3, discount_basis_points = $4, \
             notes = $5 WHERE id = $1",
        )
        .bind(self.id)
        .bind(header.client_id)
        .bind(header.locale.as_str())
        .bind(basis_points(&header))
        .bind(&header.notes)
        .execute(ctx.conn())
        .await
        .map_err(DbError::from)?;
        load_document(ctx.conn(), self.id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(locale: &str) -> HeaderInput {
        HeaderInput {
            client_id: Uuid::from_u128(3),
            locale: Some(locale.into()),
            discount_basis_points: Some(500),
            notes: Some(" Hi ".into()),
        }
    }

    #[test]
    fn command_metadata_is_fixed() {
        assert_eq!(CreateDocument::NAME, "documents.create");
        assert_eq!(UpdateHeader::NAME, "documents.update_header");
        assert_eq!(CreateDocument::PERMISSION, Permission::DocumentsWrite);
        assert_eq!(UpdateHeader::PERMISSION, Permission::DocumentsWrite);
        assert_eq!(DRAFT, "draft");
    }

    #[test]
    fn audit_input_holds_the_normalized_header() {
        let client = Uuid::from_u128(3).to_string();
        let normalized = json!({
            "client_id": client,
            "locale": "en",
            "discount_basis_points": 500,
            "notes": "Hi",
        });
        let create = CreateDocument {
            kind: "quote".into(),
            header: input("en"),
        };
        let expected = json!({ "kind": "quote", "header": normalized });
        assert_eq!(create.audit_input(), expected);
        let id = Uuid::from_u128(9);
        let update = UpdateHeader {
            id,
            expected_version: 2,
            header: input("en"),
        };
        let expected = json!({ "id": id.to_string(), "expected_version": 2, "header": normalized });
        assert_eq!(update.audit_input(), expected);
        let raw = input("xx");
        assert_eq!(normalized_header(&raw), json!(raw));
        assert_eq!(normalized_header(&raw)["notes"], " Hi ");
    }

    #[test]
    fn refusals_tell_missing_stale_and_not_editable_apart() {
        assert_eq!(refusal(None, 1, DRAFT, not_editable), AppError::NotFound);
        let cases = [
            ((2, "draft"), "stale_version"),
            ((2, "issued"), "stale_version"),
            ((1, "issued"), "not_editable"),
            ((1, "draft"), "stale_version"),
        ];
        for ((version, status), code) in cases {
            let error = refusal(Some((version, status.into())), 1, DRAFT, not_editable);
            assert_eq!(error.code(), code, "{version} {status}");
            assert_eq!(error.status_code(), 409);
        }
        let cases = [
            ((2, "sent"), "stale_version"),
            ((1, "accepted"), "invalid_transition"),
            ((1, "sent"), "stale_version"),
        ];
        for ((version, status), code) in cases {
            let error = refusal(
                Some((version, status.into())),
                1,
                "sent",
                invalid_transition,
            );
            assert_eq!(error.code(), code, "{version} {status}");
        }
        assert_eq!(invalid_transition().status_code(), 409);
    }

    #[test]
    fn discounts_bind_as_wide_integers() {
        let header = ResolvedHeader {
            client_id: Uuid::from_u128(1),
            locale: Locale::Nl,
            discount_basis_points: Some(10_000),
            notes: None,
        };
        assert_eq!(basis_points(&header), Some(10_000));
        let none = ResolvedHeader {
            discount_basis_points: None,
            ..header
        };
        assert_eq!(basis_points(&none), None);
    }
}
