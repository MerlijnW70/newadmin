use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use commands::{AuditEntry, PERMISSION_DENIED, list_recent};
use kernel::{AppError, Permission, role_allows};
use serde::{Deserialize, Serialize};

use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const AUDIT_PATH: &str = "/api/v1/audit";
pub const DEFAULT_LIMIT: i64 = 50;

#[derive(Debug, Deserialize)]
pub struct AuditQuery {
    limit: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct AuditBody {
    entries: Vec<AuditEntry>,
}

pub fn router() -> Router<AppState> {
    Router::new().route(AUDIT_PATH, get(list))
}

async fn list(
    State(state): State<AppState>,
    current: CurrentTenant,
    Query(query): Query<AuditQuery>,
) -> Result<Json<AuditBody>, ApiError> {
    if !role_allows(current.role, Permission::AuditRead) {
        return Err(AppError::Denied {
            code: PERMISSION_DENIED,
        }
        .into());
    }
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT);
    let entries = list_recent(db, current.tenant, limit).await?;
    Ok(Json(AuditBody { entries }))
}
