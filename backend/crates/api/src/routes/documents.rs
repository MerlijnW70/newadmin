use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use commands::{Command, PERMISSION_DENIED, execute};
use db::Db;
use documents::{
    AddLine, CreateDocument, Document, DocumentPage, DocumentQuery, HeaderInput, LineInput,
    MoveLine, RemoveLine, UpdateHeader, UpdateLine,
};
use kernel::{Actor, ActorKind, AppError, Permission, role_allows};
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};

use crate::error_response::ErrorResponse;
use crate::extract::{ApiJson, ApiPath, ApiQuery};
use crate::routes::members::path_id;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const DOCUMENTS_PATH: &str = "/api/v1/documents";
pub const DOCUMENT_PATH: &str = "/api/v1/documents/{id}";
pub const LINES_PATH: &str = "/api/v1/documents/{id}/lines";
pub const LINE_PATH: &str = "/api/v1/documents/{id}/lines/{line_id}";
pub const MOVE_PATH: &str = "/api/v1/documents/{id}/lines/{line_id}/move";

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateDocumentBody {
    kind: String,
    header: HeaderInput,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct HeaderBody {
    version: i32,
    header: HeaderInput,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AddLineBody {
    version: i32,
    line: LineInput,
    position: Option<u32>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct LineBody {
    version: i32,
    line: LineInput,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct MoveBody {
    version: i32,
    position: u32,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct VersionQuery {
    version: i32,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(DOCUMENTS_PATH, get(list_documents).post(create_document))
        .route(DOCUMENT_PATH, get(get_document).put(update_header))
        .route(LINES_PATH, post(add_line))
        .route(LINE_PATH, put(update_line).delete(remove_line))
        .route(MOVE_PATH, post(move_line))
}

fn db_of(state: &AppState) -> Result<&Db, AppError> {
    state.db.as_ref().ok_or(AppError::Unavailable)
}

fn readable(current: &CurrentTenant) -> Result<(), AppError> {
    if role_allows(current.role, Permission::DocumentsRead) {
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
    path = DOCUMENTS_PATH,
    tag = "documents",
    params(
        ("kind" = Option<String>, Query, description = "Only quotes or only invoices"),
        ("client_id" = Option<Uuid>, Query, description = "Only documents for this client"),
        ("limit" = Option<i64>, Query, description = "Page size, clamped to 1..=100, default 50"),
        ("cursor" = Option<String>, Query, description = "The next_cursor of the previous page"),
    ),
    responses(
        (status = 200, description = "One page of documents, newest first", body = DocumentPage),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_documents(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiQuery(query): ApiQuery<DocumentQuery>,
) -> Result<Json<DocumentPage>, ApiError> {
    readable(&current)?;
    let page = documents::list_documents(db_of(&state)?, current.tenant, query).await?;
    Ok(Json(page))
}

#[utoipa::path(
    post,
    path = DOCUMENTS_PATH,
    tag = "documents",
    request_body = CreateDocumentBody,
    responses(
        (status = 201, description = "Draft created", body = Document),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn create_document(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiJson(body): ApiJson<CreateDocumentBody>,
) -> Result<(StatusCode, Json<Document>), ApiError> {
    let command = CreateDocument {
        kind: body.kind,
        header: body.header,
    };
    let document = run(&state, current, command).await?;
    Ok((StatusCode::CREATED, Json(document)))
}

#[utoipa::path(
    get,
    path = DOCUMENT_PATH,
    tag = "documents",
    params(("id" = Uuid, Path, description = "Document id")),
    responses(
        (status = 200, description = "The document with its totals", body = Document),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn get_document(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Document>, ApiError> {
    let id = path_id(&id)?;
    readable(&current)?;
    let document = documents::get_document(db_of(&state)?, current.tenant, id).await?;
    Ok(Json(document))
}

#[utoipa::path(
    put,
    path = DOCUMENT_PATH,
    tag = "documents",
    params(("id" = Uuid, Path, description = "Document id")),
    request_body = HeaderBody,
    responses(
        (status = 200, description = "Header replaced", body = Document),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn update_header(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<HeaderBody>,
) -> Result<Json<Document>, ApiError> {
    let command = UpdateHeader {
        id: path_id(&id)?,
        expected_version: body.version,
        header: body.header,
    };
    Ok(Json(run(&state, current, command).await?))
}

#[utoipa::path(
    post,
    path = LINES_PATH,
    tag = "documents",
    params(("id" = Uuid, Path, description = "Document id")),
    request_body = AddLineBody,
    responses(
        (status = 201, description = "Line added", body = Document),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn add_line(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<AddLineBody>,
) -> Result<(StatusCode, Json<Document>), ApiError> {
    let command = AddLine {
        id: path_id(&id)?,
        expected_version: body.version,
        line: body.line,
        position: body.position,
    };
    let document = run(&state, current, command).await?;
    Ok((StatusCode::CREATED, Json(document)))
}

#[utoipa::path(
    put,
    path = LINE_PATH,
    tag = "documents",
    params(
        ("id" = Uuid, Path, description = "Document id"),
        ("line_id" = Uuid, Path, description = "Line id"),
    ),
    request_body = LineBody,
    responses(
        (status = 200, description = "Line replaced", body = Document),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn update_line(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath((id, line_id)): ApiPath<(String, String)>,
    ApiJson(body): ApiJson<LineBody>,
) -> Result<Json<Document>, ApiError> {
    let command = UpdateLine {
        id: path_id(&id)?,
        expected_version: body.version,
        line_id: path_id(&line_id)?,
        line: body.line,
    };
    Ok(Json(run(&state, current, command).await?))
}

#[utoipa::path(
    delete,
    path = LINE_PATH,
    tag = "documents",
    params(
        ("id" = Uuid, Path, description = "Document id"),
        ("line_id" = Uuid, Path, description = "Line id"),
        VersionQuery,
    ),
    responses(
        (status = 200, description = "Line removed", body = Document),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn remove_line(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath((id, line_id)): ApiPath<(String, String)>,
    ApiQuery(query): ApiQuery<VersionQuery>,
) -> Result<Json<Document>, ApiError> {
    let command = RemoveLine {
        id: path_id(&id)?,
        expected_version: query.version,
        line_id: path_id(&line_id)?,
    };
    Ok(Json(run(&state, current, command).await?))
}

#[utoipa::path(
    post,
    path = MOVE_PATH,
    tag = "documents",
    params(
        ("id" = Uuid, Path, description = "Document id"),
        ("line_id" = Uuid, Path, description = "Line id"),
    ),
    request_body = MoveBody,
    responses(
        (status = 200, description = "Line moved", body = Document),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn move_line(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath((id, line_id)): ApiPath<(String, String)>,
    ApiJson(body): ApiJson<MoveBody>,
) -> Result<Json<Document>, ApiError> {
    let command = MoveLine {
        id: path_id(&id)?,
        expected_version: body.version,
        line_id: path_id(&line_id)?,
        position: body.position,
    };
    Ok(Json(run(&state, current, command).await?))
}
