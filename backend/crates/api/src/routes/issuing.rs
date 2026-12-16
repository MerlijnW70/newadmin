use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use commands::{Command, execute};
use documents::Document;
use invoicing::choice::QuantityChoice;
use invoicing::{AcceptQuote, ConvertQuote, CreditInvoice, DeclineQuote, IssueInvoice, SendQuote};
use kernel::Actor;
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error_response::ErrorResponse;
use crate::extract::{ApiJson, ApiPath};
use crate::routes::members::path_id;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const ISSUE_PATH: &str = "/api/v1/documents/{id}/issue";
pub const SEND_PATH: &str = "/api/v1/documents/{id}/send";
pub const ACCEPT_PATH: &str = "/api/v1/documents/{id}/accept";
pub const DECLINE_PATH: &str = "/api/v1/documents/{id}/decline";
pub const CREDIT_PATH: &str = "/api/v1/documents/{id}/credit";
pub const CONVERT_PATH: &str = "/api/v1/documents/{id}/convert";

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

#[derive(Debug, Deserialize, ToSchema)]
pub struct AcceptBody {
    version: i32,
    signer_name: String,
    signer_email: Option<String>,
    include_optional: Option<Vec<Uuid>>,
    quantities: Option<Vec<QuantityChoice>>,
    allow_expired: Option<bool>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ConvertBody {
    version: i32,
    include_optional: Option<Vec<Uuid>>,
    quantities: Option<Vec<QuantityChoice>>,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(ISSUE_PATH, post(issue_invoice))
        .route(SEND_PATH, post(send_quote))
        .route(ACCEPT_PATH, post(accept_quote))
        .route(DECLINE_PATH, post(decline_quote))
        .route(CREDIT_PATH, post(credit_invoice))
        .route(CONVERT_PATH, post(convert_quote))
}

async fn run<C: Command>(
    state: &AppState,
    current: CurrentTenant,
    command: C,
) -> Result<C::Output, ApiError> {
    let db = state.db()?;
    let actor = Actor::human(current.user_id);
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
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<IssueBody>,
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
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<SendBody>,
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
    request_body = AcceptBody,
    responses(
        (status = 200, description = "Quote accepted with what the client chose", body = Document),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn accept_quote(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<AcceptBody>,
) -> Result<Json<Document>, ApiError> {
    let command = AcceptQuote {
        id: path_id(&id)?,
        expected_version: body.version,
        signer_name: body.signer_name,
        signer_email: body.signer_email,
        include_optional: body.include_optional,
        quantities: body.quantities,
        allow_expired: body.allow_expired,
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
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<DecisionBody>,
) -> Result<Json<Document>, ApiError> {
    let command = DeclineQuote {
        id: path_id(&id)?,
        expected_version: body.version,
    };
    Ok(Json(run(&state, current, command).await?))
}

#[utoipa::path(
    post,
    path = CREDIT_PATH,
    tag = "documents",
    params(("id" = Uuid, Path, description = "Invoice id")),
    request_body = DecisionBody,
    responses(
        (status = 201, description = "Draft credit note created", body = Document),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn credit_invoice(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<DecisionBody>,
) -> Result<(StatusCode, Json<Document>), ApiError> {
    let command = CreditInvoice {
        id: path_id(&id)?,
        expected_version: body.version,
    };
    let document = run(&state, current, command).await?;
    Ok((StatusCode::CREATED, Json(document)))
}

#[utoipa::path(
    post,
    path = CONVERT_PATH,
    tag = "documents",
    params(("id" = Uuid, Path, description = "Quote id")),
    request_body = ConvertBody,
    responses(
        (status = 201, description = "Draft invoice created", body = Document),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn convert_quote(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<ConvertBody>,
) -> Result<(StatusCode, Json<Document>), ApiError> {
    let command = ConvertQuote {
        id: path_id(&id)?,
        expected_version: body.version,
        include_optional: body.include_optional,
        quantities: body.quantities,
    };
    let document = run(&state, current, command).await?;
    Ok((StatusCode::CREATED, Json(document)))
}
