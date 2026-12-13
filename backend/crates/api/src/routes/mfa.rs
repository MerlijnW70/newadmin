use std::net::SocketAddr;

use auth::{EventContext, MfaStatus, RecoveryCodes, TotpSetup, request_context};
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::client::user_agent;
use crate::error_response::ErrorResponse;
use crate::extract::ApiJson;
use crate::routes::auth::{caller, db_of};
use crate::session::cookies::device_token;
use crate::session::{CurrentUser, RecentUser};
use crate::{ApiError, AppState};

pub const MFA_PATH: &str = "/api/v1/account/mfa";
pub const TOTP_PATH: &str = "/api/v1/account/mfa/totp";
pub const CONFIRM_PATH: &str = "/api/v1/account/mfa/totp/confirm";
pub const DISABLE_PATH: &str = "/api/v1/account/mfa/totp/disable";
pub const RECOVERY_PATH: &str = "/api/v1/account/mfa/recovery-codes";

type Connect = Option<Extension<ConnectInfo<SocketAddr>>>;

#[derive(Debug, Deserialize, ToSchema)]
pub struct CodeBody {
    code: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct DisableBody {
    #[schema(format = Password)]
    current_password: String,
    code: String,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(MFA_PATH, get(mfa_status))
        .route(TOTP_PATH, post(start_totp))
        .route(CONFIRM_PATH, post(confirm_totp))
        .route(DISABLE_PATH, post(disable_totp))
        .route(RECOVERY_PATH, post(regenerate_recovery_codes))
}

async fn context(
    state: &AppState,
    current: &CurrentUser,
    connect: Connect,
    headers: &HeaderMap,
) -> Result<EventContext, ApiError> {
    let ip = caller(state, connect, headers);
    let device = device_token(headers, &state.settings);
    let db = db_of(state)?;
    let user = current.user_id;
    Ok(request_context(db, user, ip, user_agent(headers), device.as_ref()).await?)
}

#[utoipa::path(
    get,
    path = MFA_PATH,
    tag = "account",
    responses(
        (status = 200, description = "Two-factor authentication status", body = MfaStatus),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn mfa_status(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Json<MfaStatus>, ApiError> {
    let status = auth::mfa_status(db_of(&state)?, current.user_id).await?;
    Ok(Json(status))
}

#[utoipa::path(
    post,
    path = TOTP_PATH,
    tag = "account",
    responses(
        (status = 200, description = "A new pending authenticator setup", body = TotpSetup),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn start_totp(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Json<TotpSetup>, ApiError> {
    let db = db_of(&state)?;
    let key = state.settings.data_key.as_ref();
    let issuer = &state.identity.name;
    let setup = auth::start_totp(db, key, current.user_id, issuer).await?;
    Ok(Json(setup))
}

#[utoipa::path(
    post,
    path = CONFIRM_PATH,
    tag = "account",
    request_body = CodeBody,
    responses(
        (status = 200, description = "Two-factor authentication enabled; the recovery codes are shown only now", body = RecoveryCodes),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn confirm_totp(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
    current: CurrentUser,
    ApiJson(body): ApiJson<CodeBody>,
) -> Result<Json<RecoveryCodes>, ApiError> {
    let ctx = context(&state, &current, connect, &headers).await?;
    let db = db_of(&state)?;
    let key = state.settings.data_key.as_ref();
    let codes = auth::confirm_totp(db, key, current.user_id, &body.code, &ctx).await?;
    Ok(Json(codes))
}

#[utoipa::path(
    post,
    path = DISABLE_PATH,
    tag = "account",
    request_body = DisableBody,
    responses(
        (status = 204, description = "Two-factor authentication disabled"),
        (status = 403, description = "Forbidden; reauth_required when the last sign-in or re-authentication is more than 10 minutes old", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn disable_totp(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
    RecentUser(current): RecentUser,
    ApiJson(body): ApiJson<DisableBody>,
) -> Result<StatusCode, ApiError> {
    let ctx = context(&state, &current, connect, &headers).await?;
    let db = db_of(&state)?;
    let key = state.settings.data_key.as_ref();
    let password = &body.current_password;
    auth::disable_totp(db, key, current.user_id, password, &body.code, &ctx).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = RECOVERY_PATH,
    tag = "account",
    request_body = CodeBody,
    responses(
        (status = 200, description = "New recovery codes; the old ones no longer work", body = RecoveryCodes),
        (status = 403, description = "Forbidden; reauth_required when the last sign-in or re-authentication is more than 10 minutes old", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn regenerate_recovery_codes(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
    RecentUser(current): RecentUser,
    ApiJson(body): ApiJson<CodeBody>,
) -> Result<Json<RecoveryCodes>, ApiError> {
    let ctx = context(&state, &current, connect, &headers).await?;
    let db = db_of(&state)?;
    let key = state.settings.data_key.as_ref();
    let codes = auth::regenerate_recovery_codes(db, key, current.user_id, &body.code, &ctx).await?;
    Ok(Json(codes))
}
