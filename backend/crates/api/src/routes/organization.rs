use auth::limits;
use axum::extract::State;
use axum::routing::{get, patch, put};
use axum::{Json, Router};
use commands::{PERMISSION_DENIED, execute};
use kernel::{Actor, ActorKind, AppError, Permission, role_allows};
use org::{
    OrganizationLocale, OrganizationProfile, ProfileInput, RenameOrganization, RenamedOrganization,
    SetDefaultLocale, UpdateProfile, get_profile,
};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::extract::ApiJson;
use crate::routes::account::LocaleBody;
use crate::session::{CurrentTenant, RecentTenant};
use crate::{ApiError, AppState};

pub const ORGANIZATION_PATH: &str = "/api/v1/organization";
pub const DEFAULT_LOCALE_PATH: &str = "/api/v1/organization/default-locale";
pub const PROFILE_PATH: &str = "/api/v1/organization/profile";

#[derive(Debug, Deserialize, ToSchema)]
pub struct RenameBody {
    #[schema(schema_with = limits::organization_name_schema)]
    name: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ProfileBody {
    version: i32,
    profile: ProfileInput,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(ORGANIZATION_PATH, patch(rename))
        .route(DEFAULT_LOCALE_PATH, put(set_default_locale))
        .route(PROFILE_PATH, get(profile).put(update_profile))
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
    ApiJson(body): ApiJson<RenameBody>,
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
    ApiJson(body): ApiJson<LocaleBody>,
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

#[utoipa::path(
    get,
    path = PROFILE_PATH,
    tag = "organization",
    responses(
        (status = 200, description = "Business profile of the organization", body = OrganizationProfile),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn profile(
    State(state): State<AppState>,
    current: CurrentTenant,
) -> Result<Json<OrganizationProfile>, ApiError> {
    if !role_allows(current.role, Permission::DocumentsRead) {
        return Err(AppError::Denied {
            code: PERMISSION_DENIED,
        }
        .into());
    }
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    Ok(Json(get_profile(db, current.tenant).await?))
}

#[utoipa::path(
    put,
    path = PROFILE_PATH,
    tag = "organization",
    request_body = ProfileBody,
    responses(
        (status = 200, description = "Business profile replaced", body = OrganizationProfile),
        (status = 403, description = "Forbidden; reauth_required when the last sign-in or re-authentication is more than 10 minutes old", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn update_profile(
    State(state): State<AppState>,
    RecentTenant(current): RecentTenant,
    ApiJson(body): ApiJson<ProfileBody>,
) -> Result<Json<OrganizationProfile>, ApiError> {
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    let command = UpdateProfile {
        expected_version: body.version,
        profile: body.profile,
    };
    let output = execute(db, actor, current.tenant, current.role, command).await?;
    Ok(Json(output))
}
