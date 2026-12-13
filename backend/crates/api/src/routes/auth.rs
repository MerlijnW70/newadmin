use std::net::{IpAddr, SocketAddr};

use auth::limits;
use auth::{
    Account, EventContext, LoginInput, LoginOutcome, LogoutInput, NewSession, SignupInput,
    SignupOutcome, Token, load_account,
};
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

use crate::client::{client_ip, user_agent};
use crate::codes::SIGNUP_DISABLED;
use crate::error_response::ErrorResponse;
use crate::extract::ApiJson;
use crate::routes::account_mail::mail_setup;
use crate::session::CurrentSession;
use crate::session::cookies::{
    clear_csrf_cookie, clear_session_cookie, csrf_cookie, device_cookie, device_token,
    session_cookie,
};
use crate::session::extract::cookie_token;
use crate::{ApiError, AppState};

pub const REGISTER_PATH: &str = "/api/v1/auth/register";
pub const LOGIN_PATH: &str = "/api/v1/auth/login";
pub const LOGIN_MFA_PATH: &str = "/api/v1/auth/login/mfa";
pub const LOGOUT_PATH: &str = "/api/v1/auth/logout";
pub const SESSION_PATH: &str = "/api/v1/auth/session";
pub const SWITCH_PATH: &str = "/api/v1/auth/switch-organization";

#[derive(Debug, Deserialize, ToSchema)]
pub struct RegisterBody {
    email: String,
    #[schema(schema_with = limits::password_schema)]
    password: String,
    #[schema(schema_with = limits::display_name_schema)]
    display_name: String,
    #[schema(schema_with = limits::organization_name_schema)]
    organization_name: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct LoginBody {
    email: String,
    #[schema(format = Password)]
    password: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct MfaBody {
    challenge: String,
    code: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MfaChallengeBody {
    challenge: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SwitchBody {
    organization_id: TenantId,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SessionBody {
    account: Account,
    active_organization_id: Option<TenantId>,
    password_change_required: bool,
    email_verified: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IssuedBody {
    account: Account,
    active_organization_id: Option<TenantId>,
    csrf_token: String,
    password_change_required: bool,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(REGISTER_PATH, post(register))
        .route(LOGIN_PATH, post(login))
        .route(LOGIN_MFA_PATH, post(login_mfa))
        .route(LOGOUT_PATH, post(logout))
        .route(SESSION_PATH, get(session))
        .route(SWITCH_PATH, post(switch_organization))
}

pub(crate) fn db_of(state: &AppState) -> Result<&Db, AppError> {
    state.db.as_ref().ok_or(AppError::Unavailable)
}

pub(crate) fn caller(
    state: &AppState,
    connect: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: &HeaderMap,
) -> IpAddr {
    let connect = connect.map(|Extension(info)| info);
    client_ip(connect, headers, &state.settings.trusted_proxies)
}

pub(crate) async fn revoke_existing(
    db: &Db,
    headers: &HeaderMap,
    state: &AppState,
) -> Result<(), AppError> {
    if let Some(token) = cookie_token(headers, state) {
        auth::revoke_session(db, &token).await?;
    }
    Ok(())
}

pub(crate) async fn issued(
    state: &AppState,
    db: &Db,
    status: StatusCode,
    user: UserId,
    active_organization_id: Option<TenantId>,
    session: NewSession,
    device: Option<Token>,
) -> Result<Response, ApiError> {
    let account = load_account(db, user).await?;
    let csrf_token = session.csrf.encode();
    let password_change_required = auth::password_change_required(db, user).await?;
    let settings = &state.settings;
    let mut cookies = vec![
        (
            SET_COOKIE,
            session_cookie(settings, &session.token.encode()),
        ),
        (SET_COOKIE, csrf_cookie(settings, &csrf_token)),
    ];
    cookies.extend(device.map(|token| (SET_COOKIE, device_cookie(settings, &token.encode()))));
    let cookies = AppendHeaders(cookies);
    let body = IssuedBody {
        account,
        active_organization_id,
        csrf_token,
        password_change_required,
    };
    Ok((status, cookies, Json(body)).into_response())
}

#[utoipa::path(
    post,
    path = REGISTER_PATH,
    tag = "auth",
    request_body = RegisterBody,
    responses(
        (status = 201, description = "Without account mail: account created and signed in", body = IssuedBody),
        (status = 202, description = "With account mail: request accepted with an empty body and no session; a new address gets a verification mail, an existing address gets a notice mail, and both cases answer the same"),
        (status = 429, description = "rate_limited: more than 10 sign-ups from this address in an hour", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
)]
async fn register(
    State(state): State<AppState>,
    connect: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<RegisterBody>,
) -> Result<Response, ApiError> {
    if !state.settings.allow_signup {
        return Err(AppError::Denied {
            code: SIGNUP_DISABLED,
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
    let ip = caller(&state, connect, &headers);
    let context = EventContext::new(ip, user_agent(&headers), false);
    let mail = mail_setup(&state);
    let result = match auth::signup(db, &state.password_policy, mail, input, &context).await? {
        SignupOutcome::Pending => return Ok(StatusCode::ACCEPTED.into_response()),
        SignupOutcome::SignedIn(result) => result,
    };
    let active = Some(result.organization_id);
    issued(
        &state,
        db,
        StatusCode::CREATED,
        result.user_id,
        active,
        result.session,
        None,
    )
    .await
}

async fn screen_login(
    state: &AppState,
    db: &Db,
    user: UserId,
    password: &str,
    ip: IpAddr,
    headers: &HeaderMap,
) -> Result<(), AppError> {
    if !state.password_policy.is_breached(password).await? {
        return Ok(());
    }
    let device = device_token(headers, &state.settings);
    let agent = user_agent(headers);
    let ctx = auth::request_context(db, user, ip, agent, device.as_ref()).await?;
    auth::mark_password_compromised(db, user, &ctx).await
}

#[utoipa::path(
    post,
    path = LOGIN_PATH,
    tag = "auth",
    request_body = LoginBody,
    responses(
        (status = 200, description = "Signed in", body = IssuedBody),
        (status = 202, description = "Password accepted; a second factor is required", body = MfaChallengeBody),
        (status = 403, description = "Forbidden; email_not_verified when account mail is configured and the email address is not verified yet; a new verification mail is queued", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
)]
async fn login(
    State(state): State<AppState>,
    connect: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<LoginBody>,
) -> Result<Response, ApiError> {
    let db = db_of(&state)?;
    revoke_existing(db, &headers, &state).await?;
    let ip = caller(&state, connect, &headers);
    let password = body.password.clone();
    let input = LoginInput {
        email: body.email,
        password: body.password,
        ip,
        user_agent: user_agent(&headers).map(str::to_string),
        device: device_token(&headers, &state.settings),
    };
    let outcome = auth::login(db, mail_setup(&state), input).await?;
    let user = match &outcome {
        LoginOutcome::SignedIn(result) => result.user_id,
        LoginOutcome::MfaRequired { user, .. } => *user,
    };
    screen_login(&state, db, user, &password, ip, &headers).await?;
    let result = match outcome {
        LoginOutcome::SignedIn(result) => result,
        LoginOutcome::MfaRequired { challenge, .. } => {
            let body = MfaChallengeBody {
                challenge: challenge.encode(),
            };
            return Ok((StatusCode::ACCEPTED, Json(body)).into_response());
        }
    };
    let active = result.active_organization_id;
    issued(
        &state,
        db,
        StatusCode::OK,
        result.user_id,
        active,
        result.session,
        result.device,
    )
    .await
}

#[utoipa::path(
    post,
    path = LOGIN_MFA_PATH,
    tag = "auth",
    request_body = MfaBody,
    responses(
        (status = 200, description = "Signed in with the second factor", body = IssuedBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
)]
async fn login_mfa(
    State(state): State<AppState>,
    connect: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<MfaBody>,
) -> Result<Response, ApiError> {
    let db = db_of(&state)?;
    let challenge = Token::decode(&body.challenge).ok_or(AppError::Unauthorized)?;
    let ip = caller(&state, connect, &headers);
    let context = EventContext::new(ip, user_agent(&headers), false);
    let key = state.settings.data_key.as_ref();
    let result = auth::complete_mfa(db, key, &challenge, &body.code, &context).await?;
    let active = result.active_organization_id;
    issued(
        &state,
        db,
        StatusCode::OK,
        result.user_id,
        active,
        result.session,
        result.device,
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
    connect: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    current: CurrentSession,
) -> Result<Response, ApiError> {
    let device = device_token(&headers, &state.settings);
    let input = LogoutInput {
        session: &current.token,
        user: current.info.user_id,
        ip: caller(&state, connect, &headers),
        user_agent: user_agent(&headers),
        device: device.as_ref(),
    };
    auth::logout(db_of(&state)?, input).await?;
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
    let db = db_of(&state)?;
    let user = current.info.user_id;
    let account = load_account(db, user).await?;
    Ok(Json(SessionBody {
        account,
        active_organization_id: current.info.active_organization_id,
        password_change_required: auth::password_change_required(db, user).await?,
        email_verified: auth::email_verified(db, user).await?,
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
    ApiJson(body): ApiJson<SwitchBody>,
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
        None,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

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
