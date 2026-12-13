use agents::{AgentScope, CreateGrant, GrantView, RevokeGrant, Viewer, list_grants};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{delete, get};
use axum::{Json, Router};
use commands::execute;
use db::Db;
use kernel::{Actor, ActorKind, AppError, MembershipRole, TenantId};
use serde::Serialize;
use serde_json::Value;
use tools::{Effect, ToolSpec};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error_response::ErrorResponse;
use crate::extract::{ApiJson, ApiPath};
use crate::routes::members::path_id;
use crate::session::{AgentAuth, CurrentTenant, RecentTenant};
use crate::{ApiError, AppState};

pub const GRANTS_PATH: &str = "/api/v1/agents/grants";
pub const GRANT_PATH: &str = "/api/v1/agents/grants/{id}";
pub const WHOAMI_PATH: &str = "/api/v1/agent/whoami";
pub const AGENT_TOOLS_PATH: &str = "/api/v1/agent/tools";

#[derive(Debug, Serialize, ToSchema)]
pub struct GrantsBody {
    grants: Vec<GrantView>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CreatedGrantBody {
    grant: GrantView,
    token: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WhoamiBody {
    grant_id: Uuid,
    name: String,
    organization_id: TenantId,
    scopes: Vec<AgentScope>,
    role: MembershipRole,
    #[schema(format = DateTime)]
    expires_at: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AgentTool {
    name: &'static str,
    effect: Effect,
    #[schema(value_type = Object)]
    input_schema: Value,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AgentToolsBody {
    tools: Vec<AgentTool>,
}

impl From<&ToolSpec> for AgentTool {
    fn from(spec: &ToolSpec) -> AgentTool {
        AgentTool {
            name: spec.name,
            effect: spec.effect,
            input_schema: spec.input_schema.clone(),
        }
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(GRANTS_PATH, get(list_agent_grants).post(create_agent_grant))
        .route(GRANT_PATH, delete(revoke_agent_grant))
        .route(WHOAMI_PATH, get(whoami))
        .route(AGENT_TOOLS_PATH, get(agent_tools))
}

fn db_of(state: &AppState) -> Result<&Db, AppError> {
    state.db.as_ref().ok_or(AppError::Unavailable)
}

fn human(current: &CurrentTenant) -> Actor {
    Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    }
}

#[utoipa::path(
    get,
    path = GRANTS_PATH,
    tag = "agents",
    responses(
        (status = 200, description = "Your agent grants, or every grant in the organization for organization managers", body = GrantsBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_agent_grants(
    State(state): State<AppState>,
    current: CurrentTenant,
) -> Result<Json<GrantsBody>, ApiError> {
    let viewer = Viewer {
        user: current.user_id,
        role: current.role,
    };
    let grants = list_grants(db_of(&state)?, current.tenant, viewer).await?;
    Ok(Json(GrantsBody { grants }))
}

#[utoipa::path(
    post,
    path = GRANTS_PATH,
    tag = "agents",
    request_body = CreateGrant,
    responses(
        (status = 201, description = "The grant and its access token, which is shown only once", body = CreatedGrantBody),
        (status = 403, description = "Forbidden; reauth_required when the last sign-in or re-authentication is more than 10 minutes old", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn create_agent_grant(
    State(state): State<AppState>,
    RecentTenant(current): RecentTenant,
    ApiJson(body): ApiJson<CreateGrant>,
) -> Result<(StatusCode, Json<CreatedGrantBody>), ApiError> {
    let db = db_of(&state)?;
    let created = execute(db, human(&current), current.tenant, current.role, body).await?;
    let body = CreatedGrantBody {
        token: created.token.encode(),
        grant: created.grant,
    };
    Ok((StatusCode::CREATED, Json(body)))
}

#[utoipa::path(
    delete,
    path = GRANT_PATH,
    tag = "agents",
    params(("id" = Uuid, Path, description = "Grant id")),
    responses(
        (status = 204, description = "The grant and its tokens are revoked"),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn revoke_agent_grant(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<StatusCode, ApiError> {
    let command = RevokeGrant {
        grant_id: path_id(&id)?,
    };
    let db = db_of(&state)?;
    execute(db, human(&current), current.tenant, current.role, command).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    get,
    path = WHOAMI_PATH,
    tag = "agents",
    responses(
        (status = 200, description = "The grant behind the bearer token", body = WhoamiBody),
        (status = 401, description = "agent_token_invalid, with a WWW-Authenticate challenge", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("agent_bearer" = [])),
)]
async fn whoami(AgentAuth(principal): AgentAuth) -> Json<WhoamiBody> {
    Json(WhoamiBody {
        grant_id: principal.grant_id,
        name: principal.name,
        organization_id: principal.tenant,
        scopes: principal.scopes,
        role: principal.role,
        expires_at: principal.expires_at,
    })
}

#[utoipa::path(
    get,
    path = AGENT_TOOLS_PATH,
    tag = "agents",
    responses(
        (status = 200, description = "The tools the bearer token may use", body = AgentToolsBody),
        (status = 401, description = "agent_token_invalid, with a WWW-Authenticate challenge", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("agent_bearer" = [])),
)]
async fn agent_tools(AgentAuth(principal): AgentAuth) -> Json<AgentToolsBody> {
    let tools = principal.tools().into_iter().map(AgentTool::from).collect();
    Json(AgentToolsBody { tools })
}
