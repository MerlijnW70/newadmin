use commands::{Command, CommandCtx, SubjectType, after_state};
use db::DbError;
use kernel::codes::INVALID_LENGTH;
use kernel::{AppError, AppResult, Locale, Permission};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::codes::{CREDIT_NOTE_CLIENT, INVALID_TRANSITION, NOT_EDITABLE};
use crate::kind::{DocumentRelation, DocumentStatus};
use crate::model::{ClientInfo, ResolvedHeader};
use crate::model::{Document, HeaderInput};
use crate::validate::{normalize_header, validate_header};
use crate::view::load_document;

pub const STALE_NOUN: &str = "document";

pub const MAX_BUYER_REFERENCE_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreateDocument {
    pub kind: String,
    pub header: HeaderInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateHeader {
    pub id: Uuid,
    pub expected_version: i32,
    pub header: HeaderInput,
}

pub fn not_editable() -> AppError {
    AppError::Conflict {
        code: NOT_EDITABLE,
        message: "The document is no longer a draft".into(),
    }
}

pub fn buyer_reference(value: Option<&str>) -> AppResult<Option<String>> {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) if value.chars().count() > MAX_BUYER_REFERENCE_CHARS => Err(AppError::invalid(
            "buyer_reference",
            INVALID_LENGTH,
            "Buyer reference is too long",
        )),
        value => Ok(value.map(str::to_string)),
    }
}

pub(crate) fn normalized_header(input: &HeaderInput) -> Value {
    match (
        normalize_header(input),
        buyer_reference(input.buyer_reference.as_deref()),
    ) {
        (Ok(valid), Ok(reference)) => {
            let mut value = json!(valid);
            if let Some(object) = value.as_object_mut() {
                object.insert("buyer_reference".to_string(), json!(reference));
            }
            value
        }
        _ => json!(input),
    }
}

pub fn credit_note_client() -> AppError {
    AppError::invalid(
        "client_id",
        CREDIT_NOTE_CLIENT,
        "A credit note always belongs to the client of its invoice",
    )
}

async fn ensure_credit_client(conn: &mut PgConnection, id: Uuid, client: Uuid) -> AppResult<()> {
    let moved: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM documents \
         WHERE id = $1 AND relation = $2 AND client_id <> $3)",
    )
    .bind(id)
    .bind(DocumentRelation::Credits.as_str())
    .bind(client)
    .fetch_one(conn)
    .await
    .map_err(DbError::from)?;
    if moved {
        Err(credit_note_client())
    } else {
        Ok(())
    }
}

pub fn invalid_transition() -> AppError {
    AppError::Conflict {
        code: INVALID_TRANSITION,
        message: "The document cannot make this change in its current status".into(),
    }
}

fn refusal(
    stored: Option<(i32, DocumentStatus)>,
    expected: i32,
    required: DocumentStatus,
    wrong_status: fn() -> AppError,
) -> AppError {
    match stored {
        None => AppError::NotFound,
        Some((version, _)) if version != expected => AppError::stale_version(STALE_NOUN),
        Some((_, status)) if status != required => wrong_status(),
        Some(_) => AppError::stale_version(STALE_NOUN),
    }
}

async fn claim_in(
    conn: &mut PgConnection,
    id: Uuid,
    expected: i32,
    required: DocumentStatus,
    wrong_status: fn() -> AppError,
) -> AppResult<()> {
    let claimed: Option<i32> = sqlx::query_scalar(
        "UPDATE documents SET version = version + 1, updated_at = now() \
         WHERE id = $1 AND version = $2 AND status = $3 RETURNING version",
    )
    .bind(id)
    .bind(expected)
    .bind(required.as_str())
    .fetch_optional(&mut *conn)
    .await
    .map_err(DbError::from)?;
    if claimed.is_some() {
        return Ok(());
    }
    let stored: Option<(i32, String)> =
        sqlx::query_as("SELECT version, status FROM documents WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await
            .map_err(DbError::from)?;
    let stored = stored
        .map(|(version, status)| DocumentStatus::stored(&status).map(|status| (version, status)))
        .transpose()?;
    Err(refusal(stored, expected, required, wrong_status))
}

pub async fn claim(conn: &mut PgConnection, id: Uuid, expected: i32) -> AppResult<()> {
    claim_in(conn, id, expected, DocumentStatus::Draft, not_editable).await
}

pub async fn claim_status(
    conn: &mut PgConnection,
    id: Uuid,
    expected: i32,
    required: DocumentStatus,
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
) -> AppResult<(ResolvedHeader, Option<String>)> {
    let client = lookup_client(conn, input.client_id).await?;
    let header = validate_header(kind, input, client);
    combined(header, buyer_reference(input.buyer_reference.as_deref()))
}

fn combined(
    header: AppResult<ResolvedHeader>,
    reference: AppResult<Option<String>>,
) -> AppResult<(ResolvedHeader, Option<String>)> {
    match (header, reference) {
        (Ok(header), Ok(reference)) => Ok((header, reference)),
        (Err(AppError::Validation { mut fields }), Err(AppError::Validation { fields: more })) => {
            fields.extend(more);
            Err(AppError::Validation { fields })
        }
        (Err(error), _) | (_, Err(error)) => Err(error),
    }
}

fn basis_points(header: &ResolvedHeader) -> Option<i64> {
    header.discount_basis_points.map(i64::from)
}

impl Command for CreateDocument {
    const NAME: &'static str = "documents.create";
    const PERMISSION: Permission = Permission::DocumentsWrite;
    type Output = Document;

    fn audit_output(output: &Document) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Document) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Document, output.id))
    }

    fn audit_input(&self) -> Value {
        json!({ "kind": self.kind, "header": normalized_header(&self.header) })
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Document> {
        let (header, reference) = resolve(ctx.conn(), Some(&self.kind), &self.header).await?;
        let tenant = ctx.tenant();
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO documents (organization_id, kind, client_id, locale, \
             discount_basis_points, notes, buyer_reference, subject, intro) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
        )
        .bind(tenant.as_uuid())
        .bind(&self.kind)
        .bind(header.client_id)
        .bind(header.locale.as_str())
        .bind(basis_points(&header))
        .bind(&header.notes)
        .bind(reference)
        .bind(&header.subject)
        .bind(&header.intro)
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

    fn audit_output(output: &Document) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Document) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Document, output.id))
    }

    fn audit_input(&self) -> Value {
        json!({
            "id": self.id,
            "expected_version": self.expected_version,
            "header": normalized_header(&self.header),
        })
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Document> {
        let (header, reference) = resolve(ctx.conn(), None, &self.header).await?;
        claim(ctx.conn(), self.id, self.expected_version).await?;
        ensure_credit_client(ctx.conn(), self.id, header.client_id).await?;
        sqlx::query(
            "UPDATE documents SET client_id = $2, locale = $3, discount_basis_points = $4, \
             notes = $5, buyer_reference = $6, subject = $7, intro = $8 WHERE id = $1",
        )
        .bind(self.id)
        .bind(header.client_id)
        .bind(header.locale.as_str())
        .bind(basis_points(&header))
        .bind(&header.notes)
        .bind(reference)
        .bind(&header.subject)
        .bind(&header.intro)
        .execute(ctx.conn())
        .await
        .map_err(DbError::from)?;
        load_document(ctx.conn(), self.id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kernel::FieldError;
    use kernel::codes::INVALID_LENGTH;

    fn input(locale: &str) -> HeaderInput {
        HeaderInput {
            client_id: Uuid::from_u128(3),
            locale: Some(locale.into()),
            discount_basis_points: Some(500),
            notes: Some(" Hi ".into()),
            buyer_reference: Some(" PO-778 ".into()),
            subject: Some(" Spring campaign ".into()),
            intro: Some(" Dear Ms Example,\nas agreed. ".into()),
        }
    }

    fn too_long() -> AppError {
        AppError::Validation {
            fields: vec![FieldError {
                field: "buyer_reference".into(),
                code: INVALID_LENGTH,
                detail: None,
                message: "Buyer reference is too long".into(),
            }],
        }
    }

    #[test]
    fn buyer_references_are_trimmed_blank_is_none_and_at_most_two_hundred() {
        assert_eq!(MAX_BUYER_REFERENCE_CHARS, 200);
        assert_eq!(buyer_reference(None), Ok(None));
        assert_eq!(buyer_reference(Some("   ")), Ok(None));
        assert_eq!(buyer_reference(Some(" PO-778 ")), Ok(Some("PO-778".into())));
        let longest = "é".repeat(200);
        let padded = format!(" {longest} ");
        assert_eq!(buyer_reference(Some(&padded)), Ok(Some(longest)));
        assert_eq!(buyer_reference(Some(&"r".repeat(201))), Err(too_long()));
    }

    #[test]
    fn header_and_buyer_reference_errors_are_combined() {
        let header = ResolvedHeader {
            client_id: Uuid::from_u128(1),
            locale: Locale::En,
            discount_basis_points: None,
            notes: None,
            subject: None,
            intro: None,
        };
        let reference = Some("PO-1".to_string());
        let both = combined(Ok(header.clone()), Ok(reference.clone()));
        assert_eq!(both, Ok((header.clone(), reference.clone())));
        let first = FieldError {
            field: "notes".into(),
            code: INVALID_LENGTH,
            detail: None,
            message: "Notes are too long".into(),
        };
        let invalid = AppError::Validation {
            fields: vec![first.clone()],
        };
        let AppError::Validation { fields: second } = too_long() else {
            panic!()
        };
        let merged = AppError::Validation {
            fields: vec![first, second[0].clone()],
        };
        assert_eq!(combined(Err(invalid.clone()), Err(too_long())), Err(merged));
        assert_eq!(combined(Err(invalid.clone()), Ok(None)), Err(invalid));
        assert_eq!(
            combined(Ok(header.clone()), Err(too_long())),
            Err(too_long())
        );
        let missing = combined(Err(AppError::NotFound), Err(too_long()));
        assert_eq!(missing, Err(AppError::NotFound));
        let missing = combined(Err(too_long()), Err(AppError::NotFound));
        assert_eq!(missing, Err(too_long()));
    }

    #[test]
    fn command_metadata_is_fixed() {
        assert_eq!(CreateDocument::NAME, "documents.create");
        assert_eq!(UpdateHeader::NAME, "documents.update_header");
        assert_eq!(CreateDocument::PERMISSION, Permission::DocumentsWrite);
        assert_eq!(UpdateHeader::PERMISSION, Permission::DocumentsWrite);
    }

    #[test]
    fn audit_input_holds_the_normalized_header() {
        let client = Uuid::from_u128(3).to_string();
        let normalized = json!({
            "client_id": client,
            "locale": "en",
            "discount_basis_points": 500,
            "notes": "Hi",
            "buyer_reference": "PO-778",
            "subject": "Spring campaign",
            "intro": "Dear Ms Example,\nas agreed.",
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
        let mut long = input("en");
        long.buyer_reference = Some("r".repeat(201));
        assert_eq!(normalized_header(&long), json!(long));
        let mut blank = input("en");
        blank.buyer_reference = Some(" ".into());
        assert_eq!(normalized_header(&blank)["notes"], "Hi");
        assert_eq!(
            normalized_header(&blank).get("buyer_reference"),
            Some(&Value::Null)
        );
    }

    #[test]
    fn refusals_tell_missing_stale_and_not_editable_apart() {
        use DocumentStatus::{Accepted, Draft, Issued, Sent};
        assert_eq!(refusal(None, 1, Draft, not_editable), AppError::NotFound);
        let cases = [
            ((2, Draft), "stale_version"),
            ((2, Issued), "stale_version"),
            ((1, Issued), "not_editable"),
            ((1, Draft), "stale_version"),
        ];
        for ((version, status), code) in cases {
            let error = refusal(Some((version, status)), 1, Draft, not_editable);
            assert_eq!(error.code(), code, "{version} {status:?}");
            assert_eq!(error.status_code(), 409);
        }
        let cases = [
            ((2, Sent), "stale_version"),
            ((1, Accepted), "invalid_transition"),
            ((1, Sent), "stale_version"),
        ];
        for ((version, status), code) in cases {
            let error = refusal(Some((version, status)), 1, Sent, invalid_transition);
            assert_eq!(error.code(), code, "{version} {status:?}");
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
            subject: None,
            intro: None,
        };
        assert_eq!(basis_points(&header), Some(10_000));
        let none = ResolvedHeader {
            discount_basis_points: None,
            ..header
        };
        assert_eq!(basis_points(&none), None);
    }
}
