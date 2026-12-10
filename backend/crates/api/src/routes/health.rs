use axum::Json;
use axum::extract::State;
use kernel::AppError;
use serde::Serialize;
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::{ApiError, AppState};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct StatusBody {
    pub status: String,
}

fn status(text: &str) -> Json<StatusBody> {
    Json(StatusBody {
        status: text.to_string(),
    })
}

#[utoipa::path(
    get,
    path = "/health",
    tag = "system",
    responses(
        (status = 200, description = "The process is alive", body = StatusBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
)]
pub async fn health() -> Json<StatusBody> {
    status("ok")
}

#[utoipa::path(
    get,
    path = "/ready",
    tag = "system",
    responses(
        (status = 200, description = "The database is reachable", body = StatusBody),
        (status = 503, description = "The database is not reachable", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
)]
pub async fn ready(State(state): State<AppState>) -> Result<Json<StatusBody>, ApiError> {
    let db = state.db.as_ref().ok_or(ApiError(AppError::Unavailable))?;
    db.ping().await.map_err(|error| {
        tracing::warn!(error = %error, "readiness check failed");
        ApiError(AppError::Unavailable)
    })?;
    Ok(status("ready"))
}
