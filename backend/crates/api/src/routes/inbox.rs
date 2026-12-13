use axum::extract::State;
use axum::http::header::{
    CONTENT_DISPOSITION, CONTENT_SECURITY_POLICY, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use commands::execute;
use db::Db;
use inbox::{DocumentFields, InboxDocument, InboxFile, InboxPage, InboxQuery, RecordInboxFields};
use kernel::{Actor, ActorKind, AppError, Permission};
use proposals::Proposal;

use crate::error_response::ErrorResponse;
use crate::extract::{ApiJson, ApiPath, ApiQuery};
use crate::routes::einvoice::{XML_CONTENT_TYPE, allowed};
use crate::routes::members::path_id;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const INBOX_PATH: &str = "/api/v1/inbox";
pub const INBOX_DOCUMENT_PATH: &str = "/api/v1/inbox/{id}";
pub const INBOX_RAW_PATH: &str = "/api/v1/inbox/{id}/raw";
pub const INBOX_FILE_PATH: &str = "/api/v1/inbox/{id}/file";
pub const INBOX_FIELDS_PATH: &str = "/api/v1/inbox/{id}/fields";
pub const INBOX_EXTRACT_PATH: &str = "/api/v1/inbox/{id}/extract";

pub fn router() -> Router<AppState> {
    Router::new()
        .route(INBOX_PATH, get(list_inbox))
        .route(INBOX_DOCUMENT_PATH, get(get_inbox_document))
        .route(INBOX_RAW_PATH, get(inbox_raw))
        .route(INBOX_FILE_PATH, get(inbox_file))
        .route(INBOX_FIELDS_PATH, put(record_inbox_fields))
}

pub fn extract_router() -> Router<AppState> {
    Router::new().route(INBOX_EXTRACT_PATH, post(extract_inbox_fields))
}

fn readable(state: &AppState, current: &CurrentTenant) -> Result<Db, AppError> {
    allowed(current.role, Permission::DocumentsRead)?;
    state.db.clone().ok_or(AppError::Unavailable)
}

pub fn raw_headers(id: &str) -> Result<HeaderMap, AppError> {
    let disposition = format!("attachment; filename=\"inbox-{id}.xml\"");
    let disposition = HeaderValue::from_str(&disposition)
        .map_err(|error| AppError::Internal(error.to_string()))?;
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(XML_CONTENT_TYPE));
    headers.insert(CONTENT_DISPOSITION, disposition);
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    Ok(headers)
}

#[utoipa::path(
    get,
    path = INBOX_PATH,
    tag = "inbox",
    params(
        ("status" = Option<inbox::InboxStatus>, Query, description = "Only received, only invalid or only pending_extraction documents"),
        ("limit" = Option<i64>, Query, description = "Page size, clamped to 1..=100, default 50"),
        ("cursor" = Option<String>, Query, description = "The next_cursor of the previous page"),
    ),
    responses(
        (status = 200, description = "One page of inbox documents, newest first", body = InboxPage),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_inbox(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiQuery(query): ApiQuery<InboxQuery>,
) -> Result<Json<InboxPage>, ApiError> {
    let db = readable(&state, &current)?;
    Ok(Json(inbox::list_inbox(&db, current.tenant, query).await?))
}

#[utoipa::path(
    get,
    path = INBOX_DOCUMENT_PATH,
    tag = "inbox",
    params(("id" = Uuid, Path, description = "Inbox document id")),
    responses(
        (status = 200, description = "The inbox document with every parsed field, its check failures and its lines", body = InboxDocument),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn get_inbox_document(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<InboxDocument>, ApiError> {
    let id = path_id(&id)?;
    let db = readable(&state, &current)?;
    Ok(Json(
        inbox::get_inbox_document(&db, current.tenant, id).await?,
    ))
}

#[utoipa::path(
    get,
    path = INBOX_RAW_PATH,
    tag = "inbox",
    params(("id" = Uuid, Path, description = "Inbox document id")),
    responses(
        (
            status = 200,
            description = "The stored UBL exactly as it was received",
            content_type = "application/xml",
            body = String,
            headers(
                ("content-disposition" = String, description = "attachment; filename=\"inbox-<id>.xml\""),
                ("x-content-type-options" = String, description = "nosniff"),
            ),
        ),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn inbox_raw(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<Response, ApiError> {
    let id = path_id(&id)?;
    let db = readable(&state, &current)?;
    let raw = inbox::inbox_raw(&db, current.tenant, id).await?;
    Ok((raw_headers(&id.to_string())?, raw).into_response())
}

pub fn header_file_name(name: &str) -> String {
    let safe = |c: char| (c.is_ascii_graphic() || c == ' ') && c != '"' && c != '\\';
    name.chars()
        .map(|c| if safe(c) { c } else { '_' })
        .collect()
}

pub fn file_headers(file: &InboxFile) -> Result<HeaderMap, AppError> {
    let disposition = format!(
        "attachment; filename=\"{}\"",
        header_file_name(&file.file_name)
    );
    let disposition = HeaderValue::from_str(&disposition)
        .map_err(|error| AppError::Internal(error.to_string()))?;
    let content_type = HeaderValue::from_str(&file.content_type)
        .map_err(|error| AppError::Internal(error.to_string()))?;
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, content_type);
    headers.insert(CONTENT_DISPOSITION, disposition);
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static("sandbox"));
    Ok(headers)
}

#[utoipa::path(
    get,
    path = INBOX_FILE_PATH,
    tag = "inbox",
    params(("id" = Uuid, Path, description = "Inbox document id")),
    responses(
        (
            status = 200,
            description = "The uploaded file exactly as it was uploaded; Peppol documents answer 404",
            content_type = "application/octet-stream",
            body = String,
            headers(
                ("content-type" = String, description = "The sniffed type: application/xml, application/pdf, image/png or image/jpeg"),
                ("content-disposition" = String, description = "attachment; filename=\"<stored name>\""),
                ("x-content-type-options" = String, description = "nosniff"),
                ("content-security-policy" = String, description = "sandbox"),
            ),
        ),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn inbox_file(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<Response, ApiError> {
    let id = path_id(&id)?;
    let db = readable(&state, &current)?;
    let file = inbox::inbox_file(&db, current.tenant, id).await?;
    Ok((file_headers(&file)?, file.bytes).into_response())
}

#[utoipa::path(
    put,
    path = INBOX_FIELDS_PATH,
    tag = "inbox",
    params(
        ("id" = Uuid, Path, description = "Inbox document id"),
        ("idempotency-key" = Option<String>, Header, description = "Replays the first response for a repeated key"),
    ),
    request_body = DocumentFields,
    responses(
        (status = 200, description = "The document with the entered fields and its check failures; it is now received", body = InboxDocument),
        (status = 409, description = "inbox_fields_not_pending: the document does not wait for extraction", body = ErrorResponse),
        (status = 422, description = "validation_failed, with one error per invalid field", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn record_inbox_fields(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(fields): ApiJson<DocumentFields>,
) -> Result<Json<InboxDocument>, ApiError> {
    let inbox_id = path_id(&id)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    let command = RecordInboxFields { inbox_id, fields };
    let recorded = execute(db, actor, current.tenant, current.role, command).await?;
    Ok(Json(recorded))
}

#[utoipa::path(
    post,
    path = INBOX_EXTRACT_PATH,
    tag = "inbox",
    params(
        ("id" = Uuid, Path, description = "Inbox document id"),
        ("idempotency-key" = Option<String>, Header, description = "Replays the first response for a repeated key"),
    ),
    responses(
        (status = 201, description = "AI read the document; its fields wait for review as a proposal with one inbox.record_fields step", body = Proposal),
        (status = 409, description = "inbox_fields_not_pending, inbox_extraction_open or ai_extraction_unavailable", body = ErrorResponse),
        (status = 422, description = "inbox_extraction_failed: neither model gave usable fields", body = ErrorResponse),
        (status = 429, description = "ai_budget_exhausted: the organization used its AI budget for today", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn extract_inbox_fields(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<(StatusCode, Json<Proposal>), ApiError> {
    let inbox_id = path_id(&id)?;
    allowed(current.role, Permission::DocumentsWrite)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    let caller = (actor, current.role);
    let provider = state.ai.as_ref();
    let settings = &state.ai_settings;
    let proposal =
        extraction::extract(db, provider, settings, current.tenant, caller, inbox_id).await?;
    Ok((StatusCode::CREATED, Json(proposal)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r7_raw_headers_name_the_file_and_forbid_sniffing() {
        let headers = raw_headers("abc").unwrap();
        assert_eq!(headers[CONTENT_TYPE], "application/xml; charset=utf-8");
        let disposition = "attachment; filename=\"inbox-abc.xml\"";
        assert_eq!(headers[CONTENT_DISPOSITION], disposition);
        assert_eq!(headers[X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(headers.len(), 3);
        let broken = raw_headers("line\nbreak").unwrap_err();
        assert_eq!(broken.code(), "internal");
    }
}
