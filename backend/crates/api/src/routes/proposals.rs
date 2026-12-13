use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use commands::{Command, PERMISSION_DENIED, execute};
use db::Db;
use kernel::{Actor, ActorKind, AppError, Permission, role_allows};
use proposals::model::Origin;
use proposals::{
    AcknowledgeProposal, CreateProposal, Proposal, ProposalList, ProposalStepInput, RejectProposal,
    UpdateProposal, apply_proposal, settle,
};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::extract::{ApiJson, ApiPath, ApiQuery};
use crate::routes::members::path_id;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const PROPOSALS_PATH: &str = "/api/v1/ai/proposals";
pub const PROPOSAL_PATH: &str = "/api/v1/ai/proposals/{id}";
pub const APPLY_PATH: &str = "/api/v1/ai/proposals/{id}/apply";
pub const REJECT_PATH: &str = "/api/v1/ai/proposals/{id}/reject";
pub const ACKNOWLEDGE_PATH: &str = "/api/v1/ai/proposals/{id}/acknowledge";

#[derive(Debug, Deserialize, ToSchema)]
pub struct ProposalCreateBody {
    summary: String,
    steps: Vec<ProposalStepInput>,
    rationale: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ProposalUpdateBody {
    expected_version: i32,
    summary: String,
    steps: Vec<ProposalStepInput>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ProposalVersionBody {
    expected_version: i32,
}

#[derive(Debug, Deserialize)]
pub struct ProposalQuery {
    status: Option<String>,
    attention: Option<bool>,
    limit: Option<i64>,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(PROPOSALS_PATH, get(list_proposals).post(create_proposal))
        .route(PROPOSAL_PATH, get(get_proposal).put(update_proposal))
        .route(APPLY_PATH, post(apply))
        .route(REJECT_PATH, post(reject))
        .route(ACKNOWLEDGE_PATH, post(acknowledge))
}

fn db_of(state: &AppState) -> Result<&Db, AppError> {
    state.db.as_ref().ok_or(AppError::Unavailable)
}

pub(crate) fn readable(current: &CurrentTenant) -> Result<(), AppError> {
    let allowed = [Permission::ClientsRead, Permission::DocumentsRead]
        .into_iter()
        .any(|permission| role_allows(current.role, permission));
    if allowed {
        Ok(())
    } else {
        Err(AppError::Denied {
            code: PERMISSION_DENIED,
        })
    }
}

async fn run<C: Command>(
    state: &AppState,
    current: CurrentTenant,
    command: C,
) -> Result<C::Output, ApiError> {
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    let db = db_of(state)?;
    Ok(execute(db, actor, current.tenant, current.role, command).await?)
}

#[utoipa::path(
    get,
    path = PROPOSALS_PATH,
    tag = "ai",
    params(
        ("status" = Option<String>, Query, description = "Only proposals with this status: pending, rejected, applied or failed"),
        ("attention" = Option<bool>, Query, description = "Only proposals that need a human: pending, failed, or applied automatically and not yet acknowledged; overdue first"),
        ("limit" = Option<i64>, Query, description = "Page size, clamped to 1..=100, default 50"),
    ),
    responses(
        (status = 200, description = "Proposals, newest first", body = ProposalList),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_proposals(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiQuery(query): ApiQuery<ProposalQuery>,
) -> Result<Json<ProposalList>, ApiError> {
    readable(&current)?;
    let db = db_of(&state)?;
    let (status, attention, limit) = (query.status, query.attention, query.limit);
    let proposals = proposals::list_proposals(db, current.tenant, status, attention, limit);
    Ok(Json(ProposalList {
        proposals: proposals.await?,
    }))
}

#[utoipa::path(
    post,
    path = PROPOSALS_PATH,
    tag = "ai",
    request_body = ProposalCreateBody,
    responses(
        (status = 201, description = "Proposal created and settled by the autonomy policy", body = Proposal),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn create_proposal(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiJson(body): ApiJson<ProposalCreateBody>,
) -> Result<(StatusCode, Json<Proposal>), ApiError> {
    let command = CreateProposal {
        summary: body.summary,
        steps: body.steps,
        rationale: body.rationale,
        origin: Origin::Api,
        model: None,
        usage_id: None,
        untrusted: false,
    };
    let (user, tenant, role) = (current.user_id, current.tenant, current.role);
    let created = run(&state, current, command).await?;
    let proposal = settle(db_of(&state)?, user, tenant, role, created.id).await?;
    Ok((StatusCode::CREATED, Json(proposal)))
}

#[utoipa::path(
    get,
    path = PROPOSAL_PATH,
    tag = "ai",
    params(("id" = Uuid, Path, description = "Proposal id")),
    responses(
        (status = 200, description = "The proposal", body = Proposal),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn get_proposal(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Proposal>, ApiError> {
    let id = path_id(&id)?;
    readable(&current)?;
    let proposal = proposals::get_proposal(db_of(&state)?, current.tenant, id).await?;
    Ok(Json(proposal))
}

#[utoipa::path(
    put,
    path = PROPOSAL_PATH,
    tag = "ai",
    params(("id" = Uuid, Path, description = "Proposal id")),
    request_body = ProposalUpdateBody,
    responses(
        (status = 200, description = "Proposal updated", body = Proposal),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn update_proposal(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<ProposalUpdateBody>,
) -> Result<Json<Proposal>, ApiError> {
    let command = UpdateProposal {
        id: path_id(&id)?,
        expected_version: body.expected_version,
        summary: body.summary,
        steps: body.steps,
    };
    Ok(Json(run(&state, current, command).await?))
}

#[utoipa::path(
    post,
    path = APPLY_PATH,
    tag = "ai",
    params(("id" = Uuid, Path, description = "Proposal id")),
    request_body = ProposalVersionBody,
    responses(
        (status = 200, description = "The proposal after the apply, applied or failed", body = Proposal),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn apply(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<ProposalVersionBody>,
) -> Result<Json<Proposal>, ApiError> {
    let id = path_id(&id)?;
    let db = db_of(&state)?;
    let (user, tenant, role) = (current.user_id, current.tenant, current.role);
    let proposal = apply_proposal(db, user, tenant, role, id, body.expected_version).await?;
    Ok(Json(proposal))
}

#[utoipa::path(
    post,
    path = REJECT_PATH,
    tag = "ai",
    params(("id" = Uuid, Path, description = "Proposal id")),
    request_body = ProposalVersionBody,
    responses(
        (status = 200, description = "Proposal rejected", body = Proposal),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn reject(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<ProposalVersionBody>,
) -> Result<Json<Proposal>, ApiError> {
    let command = RejectProposal {
        id: path_id(&id)?,
        expected_version: body.expected_version,
    };
    Ok(Json(run(&state, current, command).await?))
}

#[utoipa::path(
    post,
    path = ACKNOWLEDGE_PATH,
    tag = "ai",
    params(("id" = Uuid, Path, description = "Proposal id")),
    request_body = ProposalVersionBody,
    responses(
        (status = 200, description = "Automatic change acknowledged", body = Proposal),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn acknowledge(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<ProposalVersionBody>,
) -> Result<Json<Proposal>, ApiError> {
    let command = AcknowledgeProposal {
        id: path_id(&id)?,
        expected_version: body.expected_version,
    };
    Ok(Json(run(&state, current, command).await?))
}
