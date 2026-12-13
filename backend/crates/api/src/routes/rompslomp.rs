use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use commands::execute;
use importer::{CommitImport, ImportReport, ImportSource, dry_run, import_has_errors};
use kernel::{Actor, ActorKind, AppError, FieldError};
use rompslomp::{AdapterSummary, RompslompClient, fetch_batch, merge_errors};
use serde::{Deserialize, Serialize};
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::codes::INVALID_ID;
use crate::error_response::ErrorResponse;
use crate::extract::ApiJson;
use crate::routes::imports::managing;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const ROMPSLOMP_PATH: &str = "/api/v1/imports/rompslomp";
pub const ROMPSLOMP_DRY_RUN_PATH: &str = "/api/v1/imports/rompslomp/dry-run";
pub const MAX_COMPANY_ID_CHARS: usize = 20;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(ROMPSLOMP_DRY_RUN_PATH, post(dry_run_rompslomp))
        .route(ROMPSLOMP_PATH, post(commit_rompslomp))
}

#[derive(Deserialize, ToSchema)]
pub struct RompslompImportRequest {
    #[schema(format = Password, write_only)]
    pub token: String,
    pub company_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct RompslompDryRun {
    pub adapter: AdapterSummary,
    pub report: ImportReport,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct RompslompImportResult {
    pub adapter: AdapterSummary,
    pub run_id: Uuid,
    pub report: ImportReport,
}

fn company_id_ok(company_id: &str) -> bool {
    (1..=MAX_COMPANY_ID_CHARS).contains(&company_id.len())
        && company_id.bytes().all(|byte| byte.is_ascii_digit())
}

fn client(state: &AppState, body: &RompslompImportRequest) -> Result<RompslompClient, ApiError> {
    if !company_id_ok(&body.company_id) {
        return Err(AppError::Validation {
            fields: vec![FieldError {
                field: "company_id".into(),
                code: INVALID_ID,
                detail: None,
                message: "The company id is a number".into(),
            }],
        }
        .into());
    }
    let base_url = &state.settings.rompslomp_base_url;
    Ok(RompslompClient::new(
        base_url,
        &body.token,
        &body.company_id,
    )?)
}

#[utoipa::path(
    post,
    path = ROMPSLOMP_DRY_RUN_PATH,
    tag = "imports",
    request_body = RompslompImportRequest,
    responses(
        (status = 200, description = "What a Rompslomp import would do; nothing is written", body = RompslompDryRun),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn dry_run_rompslomp(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiJson(body): ApiJson<RompslompImportRequest>,
) -> Result<Json<RompslompDryRun>, ApiError> {
    managing(&current)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let source = client(&state, &body)?;
    let (batch, adapter, errors) = fetch_batch(&source).await?;
    let mut report = dry_run(db, current.tenant, ImportSource::Rompslomp, &batch).await?;
    merge_errors(&mut report, errors);
    Ok(Json(RompslompDryRun { adapter, report }))
}

#[utoipa::path(
    post,
    path = ROMPSLOMP_PATH,
    tag = "imports",
    request_body = RompslompImportRequest,
    responses(
        (status = 201, description = "Rompslomp import committed", body = RompslompImportResult),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn commit_rompslomp(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiJson(body): ApiJson<RompslompImportRequest>,
) -> Result<(StatusCode, Json<RompslompImportResult>), ApiError> {
    managing(&current)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let source = client(&state, &body)?;
    let (batch, adapter, errors) = fetch_batch(&source).await?;
    if !errors.is_empty() {
        return Err(import_has_errors().into());
    }
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    let command = CommitImport {
        source: ImportSource::Rompslomp,
        batch,
    };
    let result = execute(db, actor, current.tenant, current.role, command).await?;
    let result = RompslompImportResult {
        adapter,
        run_id: result.run_id,
        report: result.report,
    };
    Ok((StatusCode::CREATED, Json(result)))
}
