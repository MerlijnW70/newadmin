use axum::Json;
use axum::extract::State;
use kernel::AppError;
use serde_json::{Value, json};

use crate::{ApiError, AppState};

pub async fn health() -> Json<Value> {
    Json(json!({ "status": "ok" }))
}

pub async fn ready(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let db = state.db.as_ref().ok_or(ApiError(AppError::Unavailable))?;
    db.ping().await.map_err(|error| {
        tracing::warn!(error = %error, "readiness check failed");
        ApiError(AppError::Unavailable)
    })?;
    Ok(Json(json!({ "status": "ready" })))
}
