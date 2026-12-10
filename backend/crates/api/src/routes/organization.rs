use axum::extract::State;
use axum::routing::patch;
use axum::{Json, Router};
use commands::execute;
use kernel::{Actor, ActorKind, AppError};
use org::{RenameOrganization, RenamedOrganization};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const ORGANIZATION_PATH: &str = "/api/v1/organization";

#[derive(Debug, Deserialize, ToSchema)]
pub struct RenameBody {
    name: String,
}

pub fn router() -> Router<AppState> {
    Router::new().route(ORGANIZATION_PATH, patch(rename))
}

#[utoipa::path(
    patch,
    path = ORGANIZATION_PATH,
    tag = "organization",
    request_body = RenameBody,
    responses(
        (status = 200, description = "Organization renamed", body = RenamedOrganization),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn rename(
    State(state): State<AppState>,
    current: CurrentTenant,
    Json(body): Json<RenameBody>,
) -> Result<Json<RenamedOrganization>, ApiError> {
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    let command = RenameOrganization { name: body.name };
    let output = execute(db, actor, current.tenant, current.role, command).await?;
    Ok(Json(output))
}
