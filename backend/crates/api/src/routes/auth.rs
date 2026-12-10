use std::net::SocketAddr;

use auth::{Account, NewSession, SignupInput, load_account};
use axum::extract::{ConnectInfo, State};
use axum::http::header::SET_COOKIE;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{AppendHeaders, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use db::Db;
use kernel::{AppError, TenantId, UserId};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::session::CurrentSession;
use crate::session::cookies::{
    clear_csrf_cookie, clear_session_cookie, csrf_cookie, session_cookie,
};
use crate::session::extract::cookie_token;
use crate::{ApiError, AppState};

pub const REGISTER_PATH: &str = "/api/v1/auth/register";
pub const LOGIN_PATH: &str = "/api/v1/auth/login";
pub const LOGOUT_PATH: &str = "/api/v1/auth/logout";
pub const SESSION_PATH: &str = "/api/v1/auth/session";
pub const SWITCH_PATH: &str = "/api/v1/auth/switch-organization";

#[derive(Debug, Deserialize, ToSchema)]
pub struct RegisterBody {
    email: String,
    #[schema(format = Password)]
    password: String,
    display_name: String,
    organization_name: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct LoginBody {
    email: String,
    #[schema(format = Password)]
    password: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SwitchBody {
    organization_id: TenantId,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SessionBody {
    account: Account,
    active_organization_id: Option<TenantId>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IssuedBody {
    account: Account,
    active_organization_id: Option<TenantId>,
    csrf_token: String,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(REGISTER_PATH, post(register))
        .route(LOGIN_PATH, post(login))
        .route(LOGOUT_PATH, post(logout))
        .route(SESSION_PATH, get(session))
        .route(SWITCH_PATH, post(switch_organization))
}

fn db_of(state: &AppState) -> Result<&Db, AppError> {
    state.db.as_ref().ok_or(AppError::Unavailable)
}

pub fn client_ip(connect: Option<ConnectInfo<SocketAddr>>) -> String {
    connect.map_or_else(
        || "unknown".to_string(),
        |ConnectInfo(addr)| addr.ip().to_string(),
    )
}

async fn revoke_existing(db: &Db, headers: &HeaderMap, state: &AppState) -> Result<(), AppError> {
    if let Some(token) = cookie_token(headers, state) {
        auth::revoke_session(db, &token).await?;
    }
    Ok(())
}

async fn issued(
    state: &AppState,
    db: &Db,
    status: StatusCode,
    user: UserId,
    active_organization_id: Option<TenantId>,
    session: NewSession,
) -> Result<Response, ApiError> {
    let account = load_account(db, user).await?;
    let csrf_token = session.csrf.encode();
    let cookies = AppendHeaders([
        (
            SET_COOKIE,
            session_cookie(&state.settings, &session.token.encode()),
        ),
        (SET_COOKIE, csrf_cookie(&state.settings, &csrf_token)),
    ]);
    let body = IssuedBody {
        account,
        active_organization_id,
        csrf_token,
    };
    Ok((status, cookies, Json(body)).into_response())
}

#[utoipa::path(
    post,
    path = REGISTER_PATH,
    tag = "auth",
    request_body = RegisterBody,
    responses(
        (status = 201, description = "Account created and signed in", body = IssuedBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
)]
async fn register(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<RegisterBody>,
) -> Result<Response, ApiError> {
    if !state.settings.allow_signup {
        return Err(AppError::Denied {
            code: "signup_disabled",
        }
        .into());
    }
    let db = db_of(&state)?;
    revoke_existing(db, &headers, &state).await?;
    let input = SignupInput {
        email: body.email,
        password: body.password,
        display_name: body.display_name,
        organization_name: body.organization_name,
    };
    let result = auth::signup(db, input).await?;
    let active = Some(result.organization_id);
    issued(
        &state,
        db,
        StatusCode::CREATED,
        result.user_id,
        active,
        result.session,
    )
    .await
}

#[utoipa::path(
    post,
    path = LOGIN_PATH,
    tag = "auth",
    request_body = LoginBody,
    responses(
        (status = 200, description = "Signed in", body = IssuedBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
)]
async fn login(
    State(state): State<AppState>,
    connect: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<LoginBody>,
) -> Result<Response, ApiError> {
    let db = db_of(&state)?;
    revoke_existing(db, &headers, &state).await?;
    let ip = client_ip(connect.map(|Extension(info)| info));
    let result = auth::login(db, &body.email, &body.password, &ip).await?;
    let active = result.active_organization_id;
    issued(
        &state,
        db,
        StatusCode::OK,
        result.user_id,
        active,
        result.session,
    )
    .await
}

#[utoipa::path(
    post,
    path = LOGOUT_PATH,
    tag = "auth",
    responses(
        (status = 204, description = "Signed out"),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn logout(
    State(state): State<AppState>,
    current: CurrentSession,
) -> Result<Response, ApiError> {
    auth::revoke_session(db_of(&state)?, &current.token).await?;
    let cookies = AppendHeaders([
        (SET_COOKIE, clear_session_cookie(&state.settings)),
        (SET_COOKIE, clear_csrf_cookie(&state.settings)),
    ]);
    Ok((StatusCode::NO_CONTENT, cookies).into_response())
}

#[utoipa::path(
    get,
    path = SESSION_PATH,
    tag = "auth",
    responses(
        (status = 200, description = "The current session", body = SessionBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn session(
    State(state): State<AppState>,
    current: CurrentSession,
) -> Result<Json<SessionBody>, ApiError> {
    let account = load_account(db_of(&state)?, current.info.user_id).await?;
    Ok(Json(SessionBody {
        account,
        active_organization_id: current.info.active_organization_id,
    }))
}

#[utoipa::path(
    post,
    path = SWITCH_PATH,
    tag = "auth",
    request_body = SwitchBody,
    responses(
        (status = 200, description = "Active organization switched", body = IssuedBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn switch_organization(
    State(state): State<AppState>,
    current: CurrentSession,
    Json(body): Json<SwitchBody>,
) -> Result<Response, ApiError> {
    let db = db_of(&state)?;
    let org = body.organization_id;
    auth::set_active_organization(db, &current.token, org).await?;
    let rotated = auth::rotate(db, &current.token).await?;
    issued(
        &state,
        db,
        StatusCode::OK,
        current.info.user_id,
        Some(org),
        rotated,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_ip_falls_back_to_unknown() {
        assert_eq!(client_ip(None), "unknown");
        let addr: SocketAddr = "10.1.2.3:4567".parse().unwrap();
        assert_eq!(client_ip(Some(ConnectInfo(addr))), "10.1.2.3");
    }

    #[test]
    fn handlers_without_a_database_are_unavailable() {
        let settings = config::Settings::from_lookup(&|_| None).unwrap();
        let identity = config::AppIdentity {
            name: "Test App".into(),
            slug: "test-app".into(),
        };
        let state = AppState::new(identity, settings, None);
        assert_eq!(db_of(&state).err(), Some(AppError::Unavailable));
    }
}
