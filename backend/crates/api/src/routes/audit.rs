use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use commands::{
    AuditEntry, PERMISSION_DENIED, SubjectType, TrailEntry, TrailPage, export_trail, list_recent,
    subject_trail,
};
use db::Db;
use kernel::Code;
use kernel::{AppError, Permission, role_allows};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::extract::{ApiPath, ApiQuery};
use crate::routes::members::path_id;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const AUDIT_PATH: &str = "/api/v1/audit";
pub const SUBJECT_PATH: &str = "/api/v1/audit/subjects/{subject_type}/{id}";
pub const EXPORT_PATH: &str = "/api/v1/audit/export";
pub const DEFAULT_LIMIT: i64 = 50;
pub const INVALID_SUBJECT_TYPE: Code = Code::new("invalid_subject_type");

#[derive(Debug, Deserialize)]
pub struct AuditQuery {
    limit: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct ExportQuery {
    after_id: Option<i64>,
    limit: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AuditBody {
    entries: Vec<AuditEntry>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TrailBody {
    entries: Vec<TrailEntry>,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(AUDIT_PATH, get(list))
        .route(SUBJECT_PATH, get(subject))
        .route(EXPORT_PATH, get(export))
}

fn auditor<'a>(state: &'a AppState, current: &CurrentTenant) -> Result<&'a Db, AppError> {
    if !role_allows(current.role, Permission::AuditRead) {
        return Err(AppError::Denied {
            code: PERMISSION_DENIED,
        });
    }
    state.db.as_ref().ok_or(AppError::Unavailable)
}

pub fn subject_type(text: &str) -> Result<SubjectType, AppError> {
    SubjectType::parse(text).ok_or_else(|| AppError::BadRequest {
        code: INVALID_SUBJECT_TYPE,
        message: "The subject type must be client, document, payment or proposal".into(),
    })
}

#[utoipa::path(
    get,
    path = AUDIT_PATH,
    tag = "audit",
    params(("limit" = Option<i64>, Query, description = "Maximum number of entries, clamped to 1..=200, default 50")),
    responses(
        (status = 200, description = "Most recent audit entries first", body = AuditBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiQuery(query): ApiQuery<AuditQuery>,
) -> Result<Json<AuditBody>, ApiError> {
    let db = auditor(&state, &current)?;
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT);
    let entries = list_recent(db, current.tenant, limit).await?;
    Ok(Json(AuditBody { entries }))
}

#[utoipa::path(
    get,
    path = SUBJECT_PATH,
    tag = "audit",
    params(
        ("subject_type" = SubjectType, Path, description = "Subject type: client, document, payment or proposal"),
        ("id" = Uuid, Path, description = "Subject id"),
    ),
    responses(
        (status = 200, description = "Every audit entry of the subject, oldest first", body = TrailBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn subject(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath((kind, id)): ApiPath<(String, String)>,
) -> Result<Json<TrailBody>, ApiError> {
    let db = auditor(&state, &current)?;
    let kind = subject_type(&kind)?;
    let id = path_id(&id)?;
    let entries = subject_trail(db, current.tenant, kind, id).await?;
    Ok(Json(TrailBody { entries }))
}

#[utoipa::path(
    get,
    path = EXPORT_PATH,
    tag = "audit",
    params(
        ("after_id" = Option<i64>, Query, description = "Only entries with a larger id; the previous page's next_after_id"),
        ("limit" = Option<i64>, Query, description = "Page size, clamped to 1..=5000, default 1000"),
    ),
    responses(
        (status = 200, description = "Audit entries by ascending id", body = TrailPage),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn export(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiQuery(query): ApiQuery<ExportQuery>,
) -> Result<Json<TrailPage>, ApiError> {
    let db = auditor(&state, &current)?;
    let page = export_trail(db, current.tenant, query.after_id, query.limit).await?;
    Ok(Json(page))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subject_types_parse_or_are_bad_requests() {
        assert_eq!(subject_type("payment"), Ok(SubjectType::Payment));
        let error = subject_type("invoice").unwrap_err();
        assert_eq!(error.code(), "invalid_subject_type");
        assert_eq!(error.status_code(), 400);
    }
}
