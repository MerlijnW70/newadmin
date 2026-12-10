use axum::extract::{Path, State};
use axum::routing::post;
use axum::{Json, Router};
use commands::{Command, execute};
use documents::Document;
use invoicing::{AcceptQuote, DeclineQuote, IssueInvoice, SendQuote};
use kernel::{Actor, ActorKind, AppError};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::routes::members::path_id;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const ISSUE_PATH: &str = "/api/v1/documents/{id}/issue";
pub const SEND_PATH: &str = "/api/v1/documents/{id}/send";
pub const ACCEPT_PATH: &str = "/api/v1/documents/{id}/accept";
pub const DECLINE_PATH: &str = "/api/v1/documents/{id}/decline";

#[derive(Debug, Deserialize, ToSchema)]
pub struct IssueBody {
    version: i32,
    issue_date: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SendBody {
    version: i32,
    issue_date: Option<String>,
    valid_days: Option<u16>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct DecisionBody {
    version: i32,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(ISSUE_PATH, post(issue_invoice))
        .route(SEND_PATH, post(send_quote))
        .route(ACCEPT_PATH, post(accept_quote))
        .route(DECLINE_PATH, post(decline_quote))
}

async fn run<C: Command>(
    state: &AppState,
    current: CurrentTenant,
    command: C,
) -> Result<C::Output, ApiError> {
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    Ok(execute(db, actor, current.tenant, current.role, command).await?)
}

#[utoipa::path(
    post,
    path = ISSUE_PATH,
    tag = "documents",
    params(("id" = Uuid, Path, description = "Document id")),
    request_body = IssueBody,
    responses(
        (status = 200, description = "Invoice issued with its number", body = Document),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn issue_invoice(
    State(state): State<AppState>,
    current: CurrentTenant,
    Path(id): Path<String>,
    Json(body): Json<IssueBody>,
) -> Result<Json<Document>, ApiError> {
    let command = IssueInvoice {
        id: path_id(&id)?,
        expected_version: body.version,
        issue_date: body.issue_date,
    };
    Ok(Json(run(&state, current, command).await?))
}

#[utoipa::path(
    post,
    path = SEND_PATH,
    tag = "documents",
    params(("id" = Uuid, Path, description = "Document id")),
    request_body = SendBody,
    responses(
        (status = 200, description = "Quote sent with its number", body = Document),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn send_quote(
    State(state): State<AppState>,
    current: CurrentTenant,
    Path(id): Path<String>,
    Json(body): Json<SendBody>,
) -> Result<Json<Document>, ApiError> {
    let command = SendQuote {
        id: path_id(&id)?,
        expected_version: body.version,
        issue_date: body.issue_date,
        valid_days: body.valid_days,
    };
    Ok(Json(run(&state, current, command).await?))
}

#[utoipa::path(
    post,
    path = ACCEPT_PATH,
    tag = "documents",
    params(("id" = Uuid, Path, description = "Document id")),
    request_body = DecisionBody,
    responses(
        (status = 200, description = "Quote accepted", body = Document),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn accept_quote(
    State(state): State<AppState>,
    current: CurrentTenant,
    Path(id): Path<String>,
    Json(body): Json<DecisionBody>,
) -> Result<Json<Document>, ApiError> {
    let command = AcceptQuote {
        id: path_id(&id)?,
        expected_version: body.version,
    };
    Ok(Json(run(&state, current, command).await?))
}

#[utoipa::path(
    post,
    path = DECLINE_PATH,
    tag = "documents",
    params(("id" = Uuid, Path, description = "Document id")),
    request_body = DecisionBody,
    responses(
        (status = 200, description = "Quote declined", body = Document),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn decline_quote(
    State(state): State<AppState>,
    current: CurrentTenant,
    Path(id): Path<String>,
    Json(body): Json<DecisionBody>,
) -> Result<Json<Document>, ApiError> {
    let command = DeclineQuote {
        id: path_id(&id)?,
        expected_version: body.version,
    };
    Ok(Json(run(&state, current, command).await?))
}
