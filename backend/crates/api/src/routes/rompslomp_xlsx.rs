use axum::body::Bytes;
use axum::extract::State;
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use commands::execute;
use importer::{
    CommitImport, ImportBatch, ImportError, ImportReport, ImportResult, ImportSource, dry_run,
    import_has_errors,
};
use kernel::{Actor, ActorKind, AppError};
use rompslomp::{merge_xlsx_errors, read_batch};
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::routes::imports::managing;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const XLSX_PATH: &str = "/api/v1/imports/rompslomp-xlsx";
pub const XLSX_DRY_RUN_PATH: &str = "/api/v1/imports/rompslomp-xlsx/dry-run";
pub const XLSX_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

#[derive(ToSchema)]
#[schema(value_type = String, format = Binary)]
pub struct XlsxFile(pub Vec<u8>);

pub fn router() -> Router<AppState> {
    Router::new()
        .route(XLSX_DRY_RUN_PATH, post(dry_run_xlsx))
        .route(XLSX_PATH, post(commit_xlsx))
}

pub fn is_xlsx(headers: &HeaderMap) -> bool {
    let value = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok());
    let media = value.and_then(|value| value.split(';').next());
    media.is_some_and(|media| media.trim().eq_ignore_ascii_case(XLSX_CONTENT_TYPE))
}

async fn workbook(
    headers: &HeaderMap,
    body: Bytes,
) -> Result<(ImportBatch, Vec<ImportError>), ApiError> {
    if !is_xlsx(headers) {
        return Err(AppError::UnsupportedMediaType.into());
    }
    let read = tokio::task::spawn_blocking(move || read_batch(&body))
        .await
        .map_err(|error| AppError::Internal(format!("blocking task: {error}")))?;
    Ok(read?)
}

#[utoipa::path(
    post,
    path = XLSX_DRY_RUN_PATH,
    tag = "imports",
    request_body(
        content = inline(XlsxFile),
        content_type = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        description = "A Rompslomp invoice export"
    ),
    responses(
        (status = 200, description = "What the Rompslomp export import would do; nothing is written", body = ImportReport),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn dry_run_xlsx(
    State(state): State<AppState>,
    current: CurrentTenant,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<ImportReport>, ApiError> {
    managing(&current)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let (batch, errors) = workbook(&headers, body).await?;
    let source = ImportSource::RompslompXlsx;
    let mut report = dry_run(db, current.tenant, source, &batch).await?;
    merge_xlsx_errors(&mut report, errors);
    Ok(Json(report))
}

#[utoipa::path(
    post,
    path = XLSX_PATH,
    tag = "imports",
    request_body(
        content = inline(XlsxFile),
        content_type = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        description = "A Rompslomp invoice export"
    ),
    responses(
        (status = 201, description = "Rompslomp export import committed", body = ImportResult),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn commit_xlsx(
    State(state): State<AppState>,
    current: CurrentTenant,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<ImportResult>), ApiError> {
    managing(&current)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let (batch, errors) = workbook(&headers, body).await?;
    if !errors.is_empty() {
        return Err(import_has_errors().into());
    }
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    let command = CommitImport {
        source: ImportSource::RompslompXlsx,
        batch,
    };
    let result = execute(db, actor, current.tenant, current.role, command).await?;
    Ok((StatusCode::CREATED, Json(result)))
}
