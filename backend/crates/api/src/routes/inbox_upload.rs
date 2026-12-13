use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use commands::execute;
use inbox::{InboxDocument, UploadInboxDocument};
use kernel::{Actor, ActorKind, AppError};
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const INBOX_UPLOAD_PATH: &str = "/api/v1/inbox/upload";
pub const INBOX_BODY_LIMIT_BYTES: usize = 10 * 1024 * 1024;
pub const FILE_NAME_HEADER: &str = "x-file-name";

#[derive(ToSchema)]
#[schema(value_type = String, format = Binary)]
pub struct InboxUploadFile(pub Vec<u8>);

pub fn router() -> Router<AppState> {
    Router::new().route(INBOX_UPLOAD_PATH, post(upload_inbox_document))
}

pub fn header_file_name(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(FILE_NAME_HEADER)?;
    Some(String::from_utf8_lossy(value.as_bytes()).into_owned())
}

#[utoipa::path(
    post,
    path = INBOX_UPLOAD_PATH,
    tag = "inbox",
    params(
        ("X-File-Name" = String, Header, description = "The file name, percent-encoded; only its last path segment is kept"),
    ),
    request_body(
        content = inline(InboxUploadFile),
        content_type = "application/octet-stream",
        description = "A UBL invoice or credit note, a PDF, a PNG or a JPEG; the type is read from the first bytes, never from Content-Type"
    ),
    responses(
        (status = 201, description = "The file is in the inbox: UBL is read at once, PDFs and images wait for extraction", body = InboxDocument),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn upload_inbox_document(
    State(state): State<AppState>,
    current: CurrentTenant,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<InboxDocument>), ApiError> {
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let command = UploadInboxDocument::read(header_file_name(&headers), body.to_vec()).await?;
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    let stored = execute(db, actor, current.tenant, current.role, command).await?;
    Ok((StatusCode::CREATED, Json(stored)))
}
