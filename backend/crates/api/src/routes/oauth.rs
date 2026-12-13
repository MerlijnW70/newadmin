use std::net::SocketAddr;

use auth::LoginPath;
use auth::throttle::take_slot;
use axum::body::Bytes;
use axum::extract::rejection::{FormRejection, QueryRejection};
use axum::extract::{ConnectInfo, Query, State};
use axum::http::header::{CACHE_CONTROL, LOCATION};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Form, Json, Router};
use config::OauthIssuer;
use db::Db;
use kernel::AppError;
use oauth::metadata::{
    AUTHORIZATION_SERVER_PATH, AUTHORIZE_PATH, PROTECTED_RESOURCE_MCP_PATH,
    PROTECTED_RESOURCE_PATH, REGISTER_PATH, REVOKE_PATH, TOKEN_PATH,
};
use oauth::tokens::NO_STORE;
use oauth::{AuthorizeRejection, Failure, OauthError, Params, unavailable};
use serde_json::Value;

use crate::error_response::mark_rendered;
use crate::routes::auth::caller;
use crate::{ApiError, AppState};

type Connect = Option<Extension<ConnectInfo<SocketAddr>>>;
type Pairs = Vec<(String, String)>;

const BAD_METADATA: OauthError = OauthError::new(
    "invalid_client_metadata",
    "The client metadata must be a JSON object",
);
const BAD_FORM: OauthError = OauthError::new(
    "invalid_request",
    "The body must be application/x-www-form-urlencoded",
);

pub fn router() -> Router<AppState> {
    Router::new()
        .route(PROTECTED_RESOURCE_PATH, get(resource_metadata))
        .route(PROTECTED_RESOURCE_MCP_PATH, get(resource_metadata))
        .route(AUTHORIZATION_SERVER_PATH, get(server_metadata))
        .route(REGISTER_PATH, post(register_client))
        .route(AUTHORIZE_PATH, get(authorize_request))
        .route(TOKEN_PATH, post(token))
        .route(REVOKE_PATH, post(revoke_token))
}

pub fn issuer_of(state: &AppState) -> Result<OauthIssuer, AppError> {
    state.settings.oauth_issuer().ok_or_else(unavailable)
}

fn configured(state: &AppState) -> Result<(OauthIssuer, &Db), AppError> {
    let issuer = issuer_of(state)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    Ok((issuer, db))
}

pub fn oauth_error(error: &OauthError) -> Response {
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::BAD_REQUEST);
    let headers = [(CACHE_CONTROL, NO_STORE)];
    mark_rendered((status, headers, Json(error.to_json())).into_response())
}

fn failure(failure: Failure) -> Response {
    match failure {
        Failure::Oauth(error) => oauth_error(&error),
        Failure::App(error) => ApiError(error).into_response(),
    }
}

fn found(location: String) -> Response {
    (StatusCode::FOUND, [(LOCATION, location)]).into_response()
}

async fn resource_metadata(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(oauth::protected_resource(&issuer_of(&state)?)))
}

async fn server_metadata(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    Ok(Json(oauth::authorization_server(&issuer_of(&state)?)))
}

async fn register_client(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let db = match configured(&state) {
        Ok((_, db)) => db,
        Err(error) => return ApiError(error).into_response(),
    };
    let ip = caller(&state, connect, &headers);
    if let Err(error) = take_slot(db, LoginPath::OauthRegister(ip)).await {
        return ApiError(error).into_response();
    }
    let Ok(metadata) = serde_json::from_slice::<Value>(&body) else {
        return oauth_error(&BAD_METADATA);
    };
    match oauth::register(db, &metadata, ip).await {
        Ok(client) => (StatusCode::CREATED, Json(client)).into_response(),
        Err(error) => failure(error),
    }
}

async fn authorize_request(
    State(state): State<AppState>,
    query: Result<Query<Pairs>, QueryRejection>,
) -> Response {
    let (issuer, db) = match configured(&state) {
        Ok(configured) => configured,
        Err(error) => return ApiError(error).into_response(),
    };
    let params = Params::new(query.map(|Query(pairs)| pairs).unwrap_or_default());
    match oauth::authorize(db, &issuer, &params).await {
        Ok(location) | Err(AuthorizeRejection::Redirect(location)) => found(location),
        Err(AuthorizeRejection::Shown(error)) => ApiError(error).into_response(),
    }
}

async fn token(
    State(state): State<AppState>,
    connect: Connect,
    headers: HeaderMap,
    form: Result<Form<Pairs>, FormRejection>,
) -> Response {
    let db = match configured(&state) {
        Ok((_, db)) => db,
        Err(error) => return ApiError(error).into_response(),
    };
    let ip = caller(&state, connect, &headers);
    if let Err(error) = take_slot(db, LoginPath::OauthToken(ip)).await {
        return ApiError(error).into_response();
    }
    let Ok(Form(pairs)) = form else {
        return oauth_error(&BAD_FORM);
    };
    match oauth::exchange(db, &state.settings.oauth, &Params::new(pairs)).await {
        Ok(tokens) => ([(CACHE_CONTROL, NO_STORE)], Json(tokens)).into_response(),
        Err(error) => failure(error),
    }
}

async fn revoke_token(
    State(state): State<AppState>,
    form: Result<Form<Pairs>, FormRejection>,
) -> Result<StatusCode, ApiError> {
    let (_, db) = configured(&state)?;
    let pairs = form.map(|Form(pairs)| pairs).unwrap_or_default();
    oauth::revoke(db, &Params::new(pairs)).await?;
    Ok(StatusCode::OK)
}
