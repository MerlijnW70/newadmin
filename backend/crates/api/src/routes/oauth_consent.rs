use agents::{AgentScope, scope_for};
use auth::load_account;
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use kernel::{AppError, FieldError, MembershipRole, TenantId, role_allows};
use oauth::redirect::redirect_host;
use oauth::{Approval, find_client, load_request, request_expired};
use serde::{Deserialize, Serialize};
use tools::registry;
use utoipa::ToSchema;

use crate::codes::ORGANIZATION_REQUIRED;
use crate::error_response::ErrorResponse;
use crate::extract::{ApiJson, ApiPath};
use crate::routes::members::path_id;
use crate::routes::oauth::issuer_of;
use crate::session::{CurrentUser, RecentTenant};
use crate::{ApiError, AppState};

pub const OAUTH_REQUEST_PATH: &str = "/api/v1/oauth/requests/{id}";
pub const OAUTH_DECISION_PATH: &str = "/api/v1/oauth/requests/{id}/decision";

#[derive(Debug, Serialize, ToSchema)]
pub struct ConsentOrganization {
    id: TenantId,
    name: String,
    role: MembershipRole,
    tools: Vec<&'static str>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ConsentRequestBody {
    client_name: String,
    redirect_host: String,
    scopes: Vec<AgentScope>,
    organizations: Vec<ConsentOrganization>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct DecisionBody {
    approve: bool,
    organization_id: Option<TenantId>,
    scopes: Option<Vec<String>>,
    tool_allowlist: Option<Vec<String>>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DecisionResultBody {
    redirect_to: String,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(OAUTH_REQUEST_PATH, get(consent_request))
        .route(OAUTH_DECISION_PATH, post(consent_decision))
}

pub fn exposed_tools(role: MembershipRole, scopes: &[AgentScope]) -> Vec<&'static str> {
    registry()
        .iter()
        .filter(|tool| {
            role_allows(role, tool.permission) && scopes.contains(&scope_for(tool.effect))
        })
        .map(|tool| tool.name)
        .collect()
}

fn missing_organization() -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: "organization_id".into(),
            code: ORGANIZATION_REQUIRED,
            detail: None,
            message: "Choose the organization to connect".into(),
        }],
    }
}

#[utoipa::path(
    get,
    path = OAUTH_REQUEST_PATH,
    tag = "oauth",
    params(("id" = Uuid, Path, description = "Pending authorization request id")),
    responses(
        (status = 200, description = "What the client asks for, and the organizations the user can connect", body = ConsentRequestBody),
        (status = 410, description = "oauth_request_expired when the request does not exist or has expired", body = ErrorResponse),
        (status = 503, description = "oauth_unavailable when no public origin is configured", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn consent_request(
    State(state): State<AppState>,
    current: CurrentUser,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<ConsentRequestBody>, ApiError> {
    issuer_of(&state)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let request = load_request(db, path_id(&id)?).await?;
    let request = request.ok_or_else(request_expired)?;
    let client = find_client(db, &request.client_id).await?;
    let client = client.ok_or_else(request_expired)?;
    let account = load_account(db, current.user_id).await?;
    let organizations = account
        .organizations
        .into_iter()
        .map(|organization| ConsentOrganization {
            tools: exposed_tools(organization.role, &request.scopes),
            id: organization.id,
            name: organization.name,
            role: organization.role,
        })
        .collect();
    Ok(Json(ConsentRequestBody {
        client_name: client.client_name,
        redirect_host: redirect_host(&request.redirect_uri)
            .ok_or_else(|| AppError::Internal("stored redirect URI is invalid".into()))?,
        scopes: request.scopes,
        organizations,
    }))
}

#[utoipa::path(
    post,
    path = OAUTH_DECISION_PATH,
    tag = "oauth",
    params(("id" = Uuid, Path, description = "Pending authorization request id")),
    request_body = DecisionBody,
    responses(
        (status = 200, description = "Where to send the browser: the client's redirect URI with a code, or with error=access_denied", body = DecisionResultBody),
        (status = 403, description = "Not a member of the organization; reauth_required when the last sign-in or re-authentication is more than 10 minutes old", body = ErrorResponse),
        (status = 410, description = "oauth_request_expired when the request does not exist or has expired", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn consent_decision(
    State(state): State<AppState>,
    RecentTenant(current): RecentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<DecisionBody>,
) -> Result<Json<DecisionResultBody>, ApiError> {
    let issuer = issuer_of(&state)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let id = path_id(&id)?;
    let redirect_to = if body.approve {
        let approval = Approval {
            user: current.user_id,
            organization: body.organization_id.ok_or_else(missing_organization)?,
            scopes: body.scopes,
            tool_allowlist: body.tool_allowlist,
        };
        oauth::approve(db, (&issuer, &state.settings.oauth), id, approval).await?
    } else {
        oauth::deny(db, &issuer, id).await?
    };
    Ok(Json(DecisionResultBody { redirect_to }))
}
