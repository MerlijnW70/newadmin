use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use clients::{
    ArchiveClient, Client, ClientInput, ClientPage, CreateClient, ListQuery, RestoreClient,
    UpdateClient,
};
use commands::{Command, PERMISSION_DENIED, execute};
use db::Db;
use kernel::{Actor, ActorKind, AppError, Permission, role_allows};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::extract::{ApiJson, ApiPath, ApiQuery};
use crate::routes::members::path_id;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const CLIENTS_PATH: &str = "/api/v1/clients";
pub const CLIENT_PATH: &str = "/api/v1/clients/{id}";
pub const ARCHIVE_PATH: &str = "/api/v1/clients/{id}/archive";
pub const RESTORE_PATH: &str = "/api/v1/clients/{id}/restore";

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateBody {
    version: i32,
    client: ClientInput,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct VersionBody {
    version: i32,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(CLIENTS_PATH, get(list_clients).post(create_client))
        .route(CLIENT_PATH, get(get_client).put(update_client))
        .route(ARCHIVE_PATH, post(archive_client))
        .route(RESTORE_PATH, post(restore_client))
}

fn db_of(state: &AppState) -> Result<&Db, AppError> {
    state.db.as_ref().ok_or(AppError::Unavailable)
}

fn readable(current: &CurrentTenant) -> Result<(), AppError> {
    if role_allows(current.role, Permission::ClientsRead) {
        Ok(())
    } else {
        Err(AppError::Denied {
            code: PERMISSION_DENIED,
        })
    }
}

async fn run<C: Command>(
    state: &AppState,
    current: CurrentTenant,
    command: C,
) -> Result<C::Output, ApiError> {
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    let db = db_of(state)?;
    Ok(execute(db, actor, current.tenant, current.role, command).await?)
}

#[utoipa::path(
    get,
    path = CLIENTS_PATH,
    tag = "clients",
    params(
        ("q" = Option<String>, Query, description = "Case-insensitive search in name, email, VAT number, KvK number and city"),
        ("archived" = Option<bool>, Query, description = "List archived instead of active clients"),
        ("limit" = Option<i64>, Query, description = "Page size, clamped to 1..=100, default 50"),
        ("cursor" = Option<String>, Query, description = "The next_cursor of the previous page"),
    ),
    responses(
        (status = 200, description = "One page of clients in name order", body = ClientPage),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_clients(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<ClientPage>, ApiError> {
    readable(&current)?;
    let page = clients::list_clients(db_of(&state)?, current.tenant, query).await?;
    Ok(Json(page))
}

#[utoipa::path(
    post,
    path = CLIENTS_PATH,
    tag = "clients",
    request_body = ClientInput,
    responses(
        (status = 201, description = "Client created", body = Client),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn create_client(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiJson(input): ApiJson<ClientInput>,
) -> Result<(StatusCode, Json<Client>), ApiError> {
    let client = run(&state, current, CreateClient { input }).await?;
    Ok((StatusCode::CREATED, Json(client)))
}

#[utoipa::path(
    get,
    path = CLIENT_PATH,
    tag = "clients",
    params(("id" = Uuid, Path, description = "Client id")),
    responses(
        (status = 200, description = "The client", body = Client),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn get_client(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Client>, ApiError> {
    let id = path_id(&id)?;
    readable(&current)?;
    let client = clients::get_client(db_of(&state)?, current.tenant, id).await?;
    Ok(Json(client))
}

#[utoipa::path(
    put,
    path = CLIENT_PATH,
    tag = "clients",
    params(("id" = Uuid, Path, description = "Client id")),
    request_body = UpdateBody,
    responses(
        (status = 200, description = "Client updated", body = Client),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn update_client(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<UpdateBody>,
) -> Result<Json<Client>, ApiError> {
    let command = UpdateClient {
        id: path_id(&id)?,
        expected_version: body.version,
        input: body.client,
    };
    Ok(Json(run(&state, current, command).await?))
}

#[utoipa::path(
    post,
    path = ARCHIVE_PATH,
    tag = "clients",
    params(("id" = Uuid, Path, description = "Client id")),
    request_body = VersionBody,
    responses(
        (status = 200, description = "Client archived", body = Client),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn archive_client(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<VersionBody>,
) -> Result<Json<Client>, ApiError> {
    let command = ArchiveClient {
        id: path_id(&id)?,
        expected_version: body.version,
    };
    Ok(Json(run(&state, current, command).await?))
}

#[utoipa::path(
    post,
    path = RESTORE_PATH,
    tag = "clients",
    params(("id" = Uuid, Path, description = "Client id")),
    request_body = VersionBody,
    responses(
        (status = 200, description = "Client restored", body = Client),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn restore_client(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<VersionBody>,
) -> Result<Json<Client>, ApiError> {
    let command = RestoreClient {
        id: path_id(&id)?,
        expected_version: body.version,
    };
    Ok(Json(run(&state, current, command).await?))
}
