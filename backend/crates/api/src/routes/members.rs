use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use commands::{Command, PERMISSION_DENIED, execute};
use db::Db;
use kernel::{Actor, ActorKind, AppError, Permission, UserId, role_allows};
use members::{
    Accepted, ChangeMemberRole, Invitation, InviteMember, Invited, Member, RemoveMember,
    RevokeInvitation, accept_invitation, list_invitations, list_members,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::codes::INVALID_ID;
use crate::error_response::ErrorResponse;
use crate::extract::{ApiJson, ApiPath};
use crate::session::{CurrentTenant, CurrentUser, RecentTenant};
use crate::{ApiError, AppState};

pub const MEMBERS_PATH: &str = "/api/v1/members";
pub const MEMBER_PATH: &str = "/api/v1/members/{user_id}";
pub const INVITATIONS_PATH: &str = "/api/v1/members/invitations";
pub const INVITATION_PATH: &str = "/api/v1/members/invitations/{id}";
pub const ACCEPT_PATH: &str = "/api/v1/invitations/accept";

#[derive(Debug, Serialize, ToSchema)]
pub struct MembersBody {
    members: Vec<Member>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct InvitationsBody {
    invitations: Vec<Invitation>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RoleBody {
    role: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AcceptBody {
    token: String,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(MEMBERS_PATH, get(members))
        .route(INVITATIONS_PATH, get(invitations).post(invite))
        .route(INVITATION_PATH, delete(revoke))
        .route(MEMBER_PATH, patch(change_role).delete(remove))
        .route(ACCEPT_PATH, post(accept))
}

fn db_of(state: &AppState) -> Result<&Db, AppError> {
    state.db.as_ref().ok_or(AppError::Unavailable)
}

pub fn path_id(text: &str) -> Result<Uuid, AppError> {
    Uuid::parse_str(text).map_err(|_| AppError::BadRequest {
        code: INVALID_ID,
        message: "The id in the path must be a UUID".into(),
    })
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
    path = MEMBERS_PATH,
    tag = "members",
    responses(
        (status = 200, description = "Members of the active organization", body = MembersBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn members(
    State(state): State<AppState>,
    current: CurrentTenant,
) -> Result<Json<MembersBody>, ApiError> {
    let members = list_members(db_of(&state)?, current.tenant).await?;
    Ok(Json(MembersBody { members }))
}

#[utoipa::path(
    get,
    path = INVITATIONS_PATH,
    tag = "members",
    responses(
        (status = 200, description = "Pending invitations", body = InvitationsBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn invitations(
    State(state): State<AppState>,
    current: CurrentTenant,
) -> Result<Json<InvitationsBody>, ApiError> {
    if !role_allows(current.role, Permission::MembersManage) {
        return Err(AppError::Denied {
            code: PERMISSION_DENIED,
        }
        .into());
    }
    let invitations = list_invitations(db_of(&state)?, current.tenant).await?;
    Ok(Json(InvitationsBody { invitations }))
}

#[utoipa::path(
    post,
    path = INVITATIONS_PATH,
    tag = "members",
    request_body = InviteMember,
    responses(
        (status = 201, description = "Invitation created", body = Invited),
        (status = 403, description = "Forbidden; reauth_required when the last sign-in or re-authentication is more than 10 minutes old", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn invite(
    State(state): State<AppState>,
    RecentTenant(current): RecentTenant,
    ApiJson(body): ApiJson<InviteMember>,
) -> Result<(StatusCode, Json<Invited>), ApiError> {
    let invited = run(&state, current, body).await?;
    Ok((StatusCode::CREATED, Json(invited)))
}

#[utoipa::path(
    delete,
    path = INVITATION_PATH,
    tag = "members",
    params(("id" = Uuid, Path, description = "Invitation id")),
    responses(
        (status = 204, description = "Invitation revoked"),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn revoke(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<StatusCode, ApiError> {
    let command = RevokeInvitation {
        invitation_id: path_id(&id)?,
    };
    run(&state, current, command).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    patch,
    path = MEMBER_PATH,
    tag = "members",
    params(("user_id" = Uuid, Path, description = "Member user id")),
    request_body = RoleBody,
    responses(
        (status = 200, description = "Role changed", body = Member),
        (status = 403, description = "Forbidden; reauth_required when the last sign-in or re-authentication is more than 10 minutes old", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn change_role(
    State(state): State<AppState>,
    RecentTenant(current): RecentTenant,
    ApiPath(user_id): ApiPath<String>,
    ApiJson(body): ApiJson<RoleBody>,
) -> Result<Json<Member>, ApiError> {
    let command = ChangeMemberRole {
        user_id: UserId::from_uuid(path_id(&user_id)?),
        role: body.role,
    };
    Ok(Json(run(&state, current, command).await?))
}

#[utoipa::path(
    delete,
    path = MEMBER_PATH,
    tag = "members",
    params(("user_id" = Uuid, Path, description = "Member user id")),
    responses(
        (status = 204, description = "Member removed"),
        (status = 403, description = "Forbidden; reauth_required when the last sign-in or re-authentication is more than 10 minutes old", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn remove(
    State(state): State<AppState>,
    RecentTenant(current): RecentTenant,
    ApiPath(user_id): ApiPath<String>,
) -> Result<StatusCode, ApiError> {
    let command = RemoveMember {
        user_id: UserId::from_uuid(path_id(&user_id)?),
    };
    run(&state, current, command).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = ACCEPT_PATH,
    tag = "members",
    request_body = AcceptBody,
    responses(
        (status = 200, description = "Invitation accepted", body = Accepted),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn accept(
    State(state): State<AppState>,
    user: CurrentUser,
    ApiJson(body): ApiJson<AcceptBody>,
) -> Result<Json<Accepted>, ApiError> {
    let accepted = accept_invitation(db_of(&state)?, user.user_id, &body.token).await?;
    Ok(Json(accepted))
}
