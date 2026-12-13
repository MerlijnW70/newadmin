use std::net::SocketAddr;

use auth::limits;
use auth::{ChangePassword, DeviceView, EventContext, EventPage, SessionView, request_context};
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::client::user_agent;
use crate::error_response::ErrorResponse;
use crate::extract::{ApiJson, ApiPath, ApiQuery};
use crate::routes::auth::{caller, db_of};
use crate::routes::members::path_id;
use crate::session::CurrentUser;
use crate::session::cookies::device_token;
use crate::{ApiError, AppState};

pub const PASSWORD_PATH: &str = "/api/v1/account/password";
pub const SESSIONS_PATH: &str = "/api/v1/account/sessions";
pub const SESSION_ID_PATH: &str = "/api/v1/account/sessions/{id}";
pub const REVOKE_OTHERS_PATH: &str = "/api/v1/account/sessions/revoke-others";
pub const DEVICES_PATH: &str = "/api/v1/account/devices";
pub const DEVICE_ID_PATH: &str = "/api/v1/account/devices/{id}";
pub const EVENTS_PATH: &str = "/api/v1/account/security-events";
pub const REAUTH_PATH: &str = "/api/v1/account/reauth";

type Connect = Option<Extension<ConnectInfo<SocketAddr>>>;

#[derive(Debug, Deserialize, ToSchema)]
pub struct PasswordBody {
    #[schema(format = Password)]
    current_password: String,
    #[schema(schema_with = limits::password_schema)]
    new_password: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ReauthBody {
    #[schema(format = Password)]
    password: String,
    code: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SessionsBody {
    items: Vec<SessionView>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DevicesBody {
    items: Vec<DeviceView>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RevokedBody {
    revoked: u64,
}

#[derive(Debug, Deserialize)]
pub struct EventsQuery {
    before_id: Option<i64>,
    limit: Option<i64>,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(PASSWORD_PATH, put(change_password))
        .route(SESSIONS_PATH, get(list_sessions))
        .route(SESSION_ID_PATH, delete(revoke_session))
        .route(REVOKE_OTHERS_PATH, post(revoke_others))
        .route(DEVICES_PATH, get(list_devices))
        .route(DEVICE_ID_PATH, delete(revoke_device))
        .route(EVENTS_PATH, get(list_events))
        .route(REAUTH_PATH, post(reauthenticate))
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
    put,
    path = PASSWORD_PATH,
    tag = "account",
    request_body = PasswordBody,
    responses(
        (status = 204, description = "Password changed; other sessions and devices ended"),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn change_password(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
    current: CurrentUser,
    ApiJson(body): ApiJson<PasswordBody>,
) -> Result<StatusCode, ApiError> {
    let ctx = context(&state, &current, connect, &headers).await?;
    let input = ChangePassword {
        user: current.user_id,
        session_token: &current.session.token,
        current: body.current_password,
        new: body.new_password,
        ctx,
    };
    auth::change_password(db_of(&state)?, &state.password_policy, input).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    get,
    path = SESSIONS_PATH,
    tag = "account",
    responses(
        (status = 200, description = "Active sessions, most recently seen first", body = SessionsBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_sessions(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Json<SessionsBody>, ApiError> {
    let db = db_of(&state)?;
    let items = auth::list_sessions(db, current.user_id, &current.session.token).await?;
    Ok(Json(SessionsBody { items }))
}

#[utoipa::path(
    delete,
    path = SESSION_ID_PATH,
    tag = "account",
    params(("id" = Uuid, Path, description = "Session id")),
    responses(
        (status = 204, description = "Session ended"),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn revoke_session(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
    current: CurrentUser,
    ApiPath(id): ApiPath<String>,
) -> Result<StatusCode, ApiError> {
    let id = path_id(&id)?;
    let ctx = context(&state, &current, connect, &headers).await?;
    let token = &current.session.token;
    auth::revoke_session_by_id(db_of(&state)?, current.user_id, token, id, &ctx).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = REVOKE_OTHERS_PATH,
    tag = "account",
    responses(
        (status = 200, description = "Every other session ended", body = RevokedBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn revoke_others(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
    current: CurrentUser,
) -> Result<Json<RevokedBody>, ApiError> {
    let ctx = context(&state, &current, connect, &headers).await?;
    let token = &current.session.token;
    let revoked = auth::revoke_other_sessions(db_of(&state)?, current.user_id, token, &ctx).await?;
    Ok(Json(RevokedBody { revoked }))
}

#[utoipa::path(
    get,
    path = DEVICES_PATH,
    tag = "account",
    responses(
        (status = 200, description = "Trusted devices, most recently used first", body = DevicesBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_devices(
    State(state): State<AppState>,
    headers: HeaderMap,
    current: CurrentUser,
) -> Result<Json<DevicesBody>, ApiError> {
    let device = device_token(&headers, &state.settings).map(|token| token.hash());
    let items = auth::list_devices(db_of(&state)?, current.user_id, device).await?;
    Ok(Json(DevicesBody { items }))
}

#[utoipa::path(
    delete,
    path = DEVICE_ID_PATH,
    tag = "account",
    params(("id" = Uuid, Path, description = "Trusted device id")),
    responses(
        (status = 204, description = "Device no longer trusted"),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn revoke_device(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
    current: CurrentUser,
    ApiPath(id): ApiPath<String>,
) -> Result<StatusCode, ApiError> {
    let id = path_id(&id)?;
    let ctx = context(&state, &current, connect, &headers).await?;
    auth::revoke_device(db_of(&state)?, current.user_id, id, &ctx).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    get,
    path = EVENTS_PATH,
    tag = "account",
    params(
        ("before_id" = Option<i64>, Query, description = "Return events older than this id"),
        ("limit" = Option<i64>, Query, description = "Maximum number of events, clamped to 1..=200, default 50"),
    ),
    responses(
        (status = 200, description = "Own security events, newest first", body = EventPage),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_events(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiQuery(query): ApiQuery<EventsQuery>,
) -> Result<Json<EventPage>, ApiError> {
    let db = db_of(&state)?;
    let page = auth::list_events(db, current.user_id, query.before_id, query.limit).await?;
    Ok(Json(page))
}

#[utoipa::path(
    post,
    path = REAUTH_PATH,
    tag = "account",
    request_body = ReauthBody,
    responses(
        (status = 204, description = "This session counts as freshly authenticated for 10 minutes"),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn reauthenticate(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
    current: CurrentUser,
    ApiJson(body): ApiJson<ReauthBody>,
) -> Result<StatusCode, ApiError> {
    let ctx = context(&state, &current, connect, &headers).await?;
    let db = db_of(&state)?;
    let key = state.settings.data_key.as_ref();
    let token = &current.session.token;
    let password = &body.password;
    auth::reauthenticate(db, key, current.user_id, token, password, body.code, &ctx).await?;
    Ok(StatusCode::NO_CONTENT)
}
