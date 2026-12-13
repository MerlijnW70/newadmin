use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use commands::execute;
use kernel::{Actor, ActorKind, AppError, Permission};
use mail::{MailDraft, MailView, SendDocumentMail, list_mail, mail_draft};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::extract::{ApiJson, ApiPath};
use crate::routes::einvoice::allowed;
use crate::routes::members::path_id;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const MAIL_PATH: &str = "/api/v1/documents/{id}/mail";
pub const MAIL_DRAFT_PATH: &str = "/api/v1/documents/{id}/mail/draft";

#[derive(Debug, Deserialize, ToSchema)]
pub struct MailBody {
    to: Vec<String>,
    #[serde(default)]
    cc: Vec<String>,
    subject: String,
    body: String,
    attach_pdf: bool,
    attach_ubl: bool,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(MAIL_PATH, get(list_document_mail).post(send_document_mail))
        .route(MAIL_DRAFT_PATH, get(document_mail_draft))
}

#[utoipa::path(
    get,
    path = MAIL_DRAFT_PATH,
    tag = "documents",
    params(("id" = Uuid, Path, description = "Document id")),
    responses(
        (status = 200, description = "A suggested email for the document in its language, to the client's email address", body = MailDraft),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn document_mail_draft(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<MailDraft>, ApiError> {
    let id = path_id(&id)?;
    allowed(current.role, Permission::DocumentsRead)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    Ok(Json(mail_draft(db, current.tenant, id).await?))
}

#[utoipa::path(
    post,
    path = MAIL_PATH,
    tag = "documents",
    params(
        ("id" = Uuid, Path, description = "Issued invoice or credit note, or sent or accepted quote id"),
        ("idempotency-key" = Option<String>, Header, description = "Replays the first response for a repeated key"),
    ),
    request_body = MailBody,
    responses(
        (status = 201, description = "Email queued for sending, without its body and attachment bytes", body = MailView),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn send_document_mail(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<MailBody>,
) -> Result<(StatusCode, Json<MailView>), ApiError> {
    let command = SendDocumentMail {
        document_id: path_id(&id)?,
        to: body.to,
        cc: body.cc,
        subject: body.subject,
        body: body.body,
        attach_pdf: body.attach_pdf,
        attach_ubl: body.attach_ubl,
    };
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let queued = execute(db, actor, current.tenant, current.role, command).await?;
    Ok((StatusCode::CREATED, Json(queued)))
}

#[utoipa::path(
    get,
    path = MAIL_PATH,
    tag = "documents",
    params(("id" = Uuid, Path, description = "Document id")),
    responses(
        (status = 200, description = "The emails of the document, newest first", body = Vec<MailView>),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_document_mail(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Vec<MailView>>, ApiError> {
    let id = path_id(&id)?;
    allowed(current.role, Permission::DocumentsRead)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    Ok(Json(list_mail(db, current.tenant, id).await?))
}
