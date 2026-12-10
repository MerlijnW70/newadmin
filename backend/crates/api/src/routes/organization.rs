use axum::extract::State;
use axum::routing::{patch, put};
use axum::{Json, Router};
use commands::execute;
use kernel::{Actor, ActorKind, AppError};
use org::{OrganizationLocale, RenameOrganization, RenamedOrganization, SetDefaultLocale};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::routes::account::LocaleBody;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const ORGANIZATION_PATH: &str = "/api/v1/organization";
pub const DEFAULT_LOCALE_PATH: &str = "/api/v1/organization/default-locale";

#[derive(Debug, Deserialize, ToSchema)]
pub struct RenameBody {
    name: String,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(ORGANIZATION_PATH, patch(rename))
        .route(DEFAULT_LOCALE_PATH, put(set_default_locale))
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

#[utoipa::path(
    put,
    path = DEFAULT_LOCALE_PATH,
    tag = "organization",
    request_body = LocaleBody,
    responses(
        (status = 200, description = "Default language changed", body = OrganizationLocale),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn set_default_locale(
    State(state): State<AppState>,
    current: CurrentTenant,
    Json(body): Json<LocaleBody>,
) -> Result<Json<OrganizationLocale>, ApiError> {
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    let command = SetDefaultLocale {
        locale: body.locale,
    };
    let output = execute(db, actor, current.tenant, current.role, command).await?;
    Ok(Json(output))
}
