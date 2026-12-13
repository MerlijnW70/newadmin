use std::net::SocketAddr;

use auth::limits;
use auth::{EventContext, MailSetup};
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Extension, Router};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::client::user_agent;
use crate::error_response::ErrorResponse;
use crate::extract::ApiJson;
use crate::routes::auth::{caller, db_of};
use crate::session::CurrentUser;
use crate::{ApiError, AppState};

pub const VERIFY_EMAIL_PATH: &str = "/api/v1/auth/verify-email";
pub const RESEND_PATH: &str = "/api/v1/account/verify-email/resend";
pub const RESET_PATH: &str = "/api/v1/auth/password-reset";
pub const RESET_CONFIRM_PATH: &str = "/api/v1/auth/password-reset/confirm";

type Connect = Option<Extension<ConnectInfo<SocketAddr>>>;

#[derive(Debug, Deserialize, ToSchema)]
pub struct VerifyEmailBody {
    token: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ResetBody {
    email: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ResetConfirmBody {
    token: String,
    #[schema(schema_with = limits::password_schema)]
    new_password: String,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(VERIFY_EMAIL_PATH, post(verify_email))
        .route(RESEND_PATH, post(resend))
        .route(RESET_PATH, post(request_reset))
        .route(RESET_CONFIRM_PATH, post(confirm_reset))
}

pub(crate) fn mail_setup(state: &AppState) -> Option<MailSetup<'_>> {
    let key = state.settings.data_key.as_ref()?;
    let webauthn = state.settings.webauthn.as_ref()?;
    Some(MailSetup {
        key,
        origin: &webauthn.origin,
    })
}

fn context(state: &AppState, connect: Connect, headers: &HeaderMap) -> EventContext {
    let ip = caller(state, connect, headers);
    EventContext::new(ip, user_agent(headers), false)
}

#[utoipa::path(
    post,
    path = VERIFY_EMAIL_PATH,
    tag = "auth",
    request_body = VerifyEmailBody,
    responses(
        (status = 204, description = "Email address verified"),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
)]
async fn verify_email(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
    ApiJson(body): ApiJson<VerifyEmailBody>,
) -> Result<StatusCode, ApiError> {
    let db = db_of(&state)?;
    let context = context(&state, connect, &headers);
    auth::verify_email(db, &body.token, &context).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = RESEND_PATH,
    tag = "account",
    responses(
        (status = 202, description = "A new verification mail is queued"),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn resend(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<StatusCode, ApiError> {
    let db = db_of(&state)?;
    auth::resend_verification(db, mail_setup(&state), current.user_id).await?;
    Ok(StatusCode::ACCEPTED)
}

#[utoipa::path(
    post,
    path = RESET_PATH,
    tag = "auth",
    request_body = ResetBody,
    responses(
        (status = 202, description = "If the account exists, a reset mail is queued"),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
)]
async fn request_reset(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
    ApiJson(body): ApiJson<ResetBody>,
) -> Result<StatusCode, ApiError> {
    let db = db_of(&state)?;
    let context = context(&state, connect, &headers);
    auth::request_reset(db, mail_setup(&state), &body.email, &context).await?;
    Ok(StatusCode::ACCEPTED)
}

#[utoipa::path(
    post,
    path = RESET_CONFIRM_PATH,
    tag = "auth",
    request_body = ResetConfirmBody,
    responses(
        (status = 204, description = "Password reset; every session and device ended"),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
)]
async fn confirm_reset(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
    ApiJson(body): ApiJson<ResetConfirmBody>,
) -> Result<StatusCode, ApiError> {
    let db = db_of(&state)?;
    let context = context(&state, connect, &headers);
    let setup = mail_setup(&state);
    let policy = &state.password_policy;
    auth::confirm_reset(db, policy, setup, &body.token, &body.new_password, &context).await?;
    Ok(StatusCode::NO_CONTENT)
}
