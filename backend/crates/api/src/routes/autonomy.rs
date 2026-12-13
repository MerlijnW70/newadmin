use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use commands::execute;
use kernel::{Actor, ActorKind, AppError};
use proposals::{AutonomyView, UpdateAutonomy, autonomy_view};

use crate::error_response::ErrorResponse;
use crate::extract::ApiJson;
use crate::session::{CurrentTenant, RecentTenant};
use crate::{ApiError, AppState};

pub const AUTONOMY_PATH: &str = "/api/v1/ai/autonomy";

pub fn router() -> Router<AppState> {
    Router::new().route(AUTONOMY_PATH, get(autonomy).put(update_autonomy))
}

#[utoipa::path(
    get,
    path = AUTONOMY_PATH,
    tag = "ai",
    responses(
        (status = 200, description = "The trust level of every write tool and the proposal deadline", body = AutonomyView),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn autonomy(
    State(state): State<AppState>,
    current: CurrentTenant,
) -> Result<Json<AutonomyView>, ApiError> {
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    Ok(Json(autonomy_view(db, current.tenant).await?))
}

#[utoipa::path(
    put,
    path = AUTONOMY_PATH,
    tag = "ai",
    request_body = UpdateAutonomy,
    responses(
        (status = 200, description = "Autonomy policy replaced", body = AutonomyView),
        (status = 403, description = "Forbidden; reauth_required when the last sign-in or re-authentication is more than 10 minutes old", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn update_autonomy(
    State(state): State<AppState>,
    RecentTenant(current): RecentTenant,
    ApiJson(command): ApiJson<UpdateAutonomy>,
) -> Result<Json<AutonomyView>, ApiError> {
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    let view = execute(db, actor, current.tenant, current.role, command).await?;
    Ok(Json(view))
}
