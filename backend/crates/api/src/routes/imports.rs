use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use commands::{PERMISSION_DENIED, execute};
use importer::{CommitImport, ImportReport, ImportResult, ImportRuns, dry_run, list_runs};
use kernel::{Actor, ActorKind, AppError, Permission, role_allows};

use crate::error_response::ErrorResponse;
use crate::extract::ApiJson;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const IMPORTS_PATH: &str = "/api/v1/imports";
pub const DRY_RUN_PATH: &str = "/api/v1/imports/dry-run";
pub const IMPORT_BODY_LIMIT_BYTES: usize = 25 * 1024 * 1024;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(DRY_RUN_PATH, post(dry_run_import))
        .route(IMPORTS_PATH, get(list_imports).post(commit_import))
}

pub(crate) fn managing(current: &CurrentTenant) -> Result<(), ApiError> {
    if role_allows(current.role, Permission::OrgManage) {
        Ok(())
    } else {
        Err(AppError::Denied {
            code: PERMISSION_DENIED,
        }
        .into())
    }
}

#[utoipa::path(
    post,
    path = DRY_RUN_PATH,
    tag = "imports",
    request_body = CommitImport,
    responses(
        (status = 200, description = "What the import would do; nothing is written", body = ImportReport),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn dry_run_import(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiJson(body): ApiJson<CommitImport>,
) -> Result<Json<ImportReport>, ApiError> {
    managing(&current)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let report = dry_run(db, current.tenant, body.source, &body.batch).await?;
    Ok(Json(report))
}

#[utoipa::path(
    post,
    path = IMPORTS_PATH,
    tag = "imports",
    request_body = CommitImport,
    responses(
        (status = 201, description = "Import committed", body = ImportResult),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn commit_import(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiJson(body): ApiJson<CommitImport>,
) -> Result<(StatusCode, Json<ImportResult>), ApiError> {
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    let result = execute(db, actor, current.tenant, current.role, body).await?;
    Ok((StatusCode::CREATED, Json(result)))
}

#[utoipa::path(
    get,
    path = IMPORTS_PATH,
    tag = "imports",
    responses(
        (status = 200, description = "The latest import runs, newest first", body = ImportRuns),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_imports(
    State(state): State<AppState>,
    current: CurrentTenant,
) -> Result<Json<ImportRuns>, ApiError> {
    managing(&current)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    Ok(Json(list_runs(db, current.tenant).await?))
}
