use std::net::SocketAddr;

use auth::passkey::{ceremony_invalid, unavailable};
use auth::{
    EventContext, NewPasskey, PasskeyContext, PasskeyReauth, PasskeyView, Token, request_context,
};
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::{get, patch, post};
use axum::{Extension, Json, Router};
use config::WebauthnSettings;
use db::Db;
use kernel::AppError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

use crate::client::user_agent;
use crate::error_response::ErrorResponse;
use crate::extract::{ApiJson, ApiPath};
use crate::routes::account_mail::mail_setup;
use crate::routes::auth::{IssuedBody, caller, db_of, issued, revoke_existing};
use crate::routes::members::path_id;
use crate::session::cookies::device_token;
use crate::session::{CurrentUser, RecentUser};
use crate::{ApiError, AppState};

pub const LOGIN_START_PATH: &str = "/api/v1/auth/passkey/start";
pub const LOGIN_FINISH_PATH: &str = "/api/v1/auth/passkey/finish";
pub const REGISTER_START_PATH: &str = "/api/v1/account/passkeys/register/start";
pub const REGISTER_FINISH_PATH: &str = "/api/v1/account/passkeys/register/finish";
pub const PASSKEYS_PATH: &str = "/api/v1/account/passkeys";
pub const PASSKEY_ID_PATH: &str = "/api/v1/account/passkeys/{id}";
pub const REAUTH_START_PATH: &str = "/api/v1/account/reauth/passkey/start";
pub const REAUTH_FINISH_PATH: &str = "/api/v1/account/reauth/passkey/finish";

type Connect = Option<Extension<ConnectInfo<SocketAddr>>>;

#[derive(Debug, Serialize, ToSchema)]
pub struct CeremonyBody {
    ceremony: String,
    #[schema(value_type = Object)]
    options: Value,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CredentialBody {
    ceremony: String,
    #[schema(value_type = Object)]
    credential: Value,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewPasskeyBody {
    ceremony: String,
    #[schema(value_type = Object)]
    credential: Value,
    name: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct PasskeyNameBody {
    name: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PasskeysBody {
    items: Vec<PasskeyView>,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(LOGIN_START_PATH, post(start_login))
        .route(LOGIN_FINISH_PATH, post(finish_login))
        .route(REGISTER_START_PATH, post(start_registration))
        .route(REGISTER_FINISH_PATH, post(finish_registration))
        .route(PASSKEYS_PATH, get(list_passkeys))
        .route(
            PASSKEY_ID_PATH,
            patch(rename_passkey).delete(remove_passkey),
        )
        .route(REAUTH_START_PATH, post(start_reauth))
        .route(REAUTH_FINISH_PATH, post(finish_reauth))
}

fn configured(state: &AppState) -> Result<(&Db, &WebauthnSettings), AppError> {
    let settings = state.settings.webauthn.as_ref().ok_or_else(unavailable)?;
    Ok((db_of(state)?, settings))
}

fn ceremony(text: &str) -> Result<Token, AppError> {
    Token::decode(text).ok_or_else(ceremony_invalid)
}

fn started((token, options): (Token, impl Serialize)) -> Result<Json<CeremonyBody>, AppError> {
    let options = serde_json::to_value(options)
        .map_err(|error| AppError::Internal(format!("passkey: {error}")))?;
    Ok(Json(CeremonyBody {
        ceremony: token.encode(),
        options,
    }))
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
    post,
    path = LOGIN_START_PATH,
    tag = "auth",
    responses(
        (status = 200, description = "A usernameless passkey sign-in ceremony; options are WebAuthn request options", body = CeremonyBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
)]
async fn start_login(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
) -> Result<Json<CeremonyBody>, ApiError> {
    let (db, settings) = configured(&state)?;
    let ip = caller(&state, connect, &headers);
    Ok(started(auth::start_login(db, Some(settings), ip).await?)?)
}

#[utoipa::path(
    post,
    path = LOGIN_FINISH_PATH,
    tag = "auth",
    request_body = CredentialBody,
    responses(
        (status = 200, description = "Signed in with a passkey; no second factor is asked", body = IssuedBody),
        (status = 403, description = "Forbidden; email_not_verified when account mail is configured and the email address is not verified yet; a new verification mail is queued", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
)]
async fn finish_login(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
    ApiJson(body): ApiJson<CredentialBody>,
) -> Result<Response, ApiError> {
    let (db, settings) = configured(&state)?;
    let token = ceremony(&body.ceremony)?;
    revoke_existing(db, &headers, &state).await?;
    let device = device_token(&headers, &state.settings);
    let input = PasskeyContext {
        ip: caller(&state, connect, &headers),
        user_agent: user_agent(&headers),
        device: device.as_ref(),
    };
    let credential = &body.credential;
    let mail = mail_setup(&state);
    let result = auth::finish_login(db, Some(settings), mail, &token, credential, &input).await?;
    let active = result.active_organization_id;
    let session = result.session;
    issued(
        &state,
        db,
        StatusCode::OK,
        result.user_id,
        active,
        session,
        result.device,
    )
    .await
}

#[utoipa::path(
    post,
    path = REGISTER_START_PATH,
    tag = "account",
    responses(
        (status = 200, description = "A passkey registration ceremony; options are WebAuthn creation options", body = CeremonyBody),
        (status = 403, description = "Forbidden; reauth_required when the last sign-in or re-authentication is more than 10 minutes old", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn start_registration(
    State(state): State<AppState>,
    RecentUser(current): RecentUser,
) -> Result<Json<CeremonyBody>, ApiError> {
    let (db, settings) = configured(&state)?;
    let user = current.user_id;
    Ok(started(
        auth::start_registration(db, Some(settings), user).await?,
    )?)
}

#[utoipa::path(
    post,
    path = REGISTER_FINISH_PATH,
    tag = "account",
    request_body = NewPasskeyBody,
    responses(
        (status = 201, description = "Passkey registered", body = PasskeyView),
        (status = 403, description = "Forbidden; reauth_required when the last sign-in or re-authentication is more than 10 minutes old", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn finish_registration(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
    RecentUser(current): RecentUser,
    ApiJson(body): ApiJson<NewPasskeyBody>,
) -> Result<(StatusCode, Json<PasskeyView>), ApiError> {
    let (db, settings) = configured(&state)?;
    let token = ceremony(&body.ceremony)?;
    let ctx = context(&state, &current, connect, &headers).await?;
    let input = NewPasskey {
        ceremony: &token,
        credential: &body.credential,
        name: &body.name,
    };
    let user = current.user_id;
    let view = auth::finish_registration(db, Some(settings), user, input, &ctx).await?;
    Ok((StatusCode::CREATED, Json(view)))
}

#[utoipa::path(
    get,
    path = PASSKEYS_PATH,
    tag = "account",
    responses(
        (status = 200, description = "Own passkeys, oldest first", body = PasskeysBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_passkeys(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Json<PasskeysBody>, ApiError> {
    let (db, _) = configured(&state)?;
    let items = auth::list_passkeys(db, current.user_id).await?;
    Ok(Json(PasskeysBody { items }))
}

#[utoipa::path(
    patch,
    path = PASSKEY_ID_PATH,
    tag = "account",
    params(("id" = Uuid, Path, description = "Passkey id")),
    request_body = PasskeyNameBody,
    responses(
        (status = 200, description = "Passkey renamed", body = PasskeyView),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn rename_passkey(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
    current: CurrentUser,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<PasskeyNameBody>,
) -> Result<Json<PasskeyView>, ApiError> {
    let (db, _) = configured(&state)?;
    let id = path_id(&id)?;
    let ctx = context(&state, &current, connect, &headers).await?;
    let view = auth::rename_passkey(db, current.user_id, id, &body.name, &ctx).await?;
    Ok(Json(view))
}

#[utoipa::path(
    delete,
    path = PASSKEY_ID_PATH,
    tag = "account",
    params(("id" = Uuid, Path, description = "Passkey id")),
    responses(
        (status = 204, description = "Passkey removed"),
        (status = 403, description = "Forbidden; reauth_required when the last sign-in or re-authentication is more than 10 minutes old", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn remove_passkey(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
    RecentUser(current): RecentUser,
    ApiPath(id): ApiPath<String>,
) -> Result<StatusCode, ApiError> {
    let (db, _) = configured(&state)?;
    let id = path_id(&id)?;
    let ctx = context(&state, &current, connect, &headers).await?;
    auth::remove_passkey(db, current.user_id, id, &ctx).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = REAUTH_START_PATH,
    tag = "account",
    responses(
        (status = 200, description = "A re-authentication ceremony limited to own passkeys", body = CeremonyBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn start_reauth(
    State(state): State<AppState>,
    current: CurrentUser,
) -> Result<Json<CeremonyBody>, ApiError> {
    let (db, settings) = configured(&state)?;
    Ok(started(
        auth::start_reauth(db, Some(settings), current.user_id).await?,
    )?)
}

#[utoipa::path(
    post,
    path = REAUTH_FINISH_PATH,
    tag = "account",
    request_body = CredentialBody,
    responses(
        (status = 204, description = "Re-authenticated; sensitive actions are allowed for 10 minutes"),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn finish_reauth(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
    current: CurrentUser,
    ApiJson(body): ApiJson<CredentialBody>,
) -> Result<StatusCode, ApiError> {
    let (db, settings) = configured(&state)?;
    let token = ceremony(&body.ceremony)?;
    let ctx = context(&state, &current, connect, &headers).await?;
    let input = PasskeyReauth {
        session: &current.session.token,
        ceremony: &token,
        credential: &body.credential,
    };
    auth::finish_reauth(db, Some(settings), current.user_id, input, &ctx).await?;
    Ok(StatusCode::NO_CONTENT)
}
