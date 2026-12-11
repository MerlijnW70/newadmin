use std::time::SystemTime;

use auth::{SessionInfo, Token, is_fresh, resolve_session};
use axum::extract::FromRequestParts;
use axum::http::HeaderMap;
use axum::http::request::Parts;
use db::{Db, DbError};
use kernel::{AppError, MembershipRole, TenantId, UserId};

use crate::session::cookies::{read_cookie, session_name};
use crate::{ApiError, AppState};

#[derive(Debug, Clone)]
pub struct CurrentSession {
    pub token: Token,
    pub info: SessionInfo,
}

#[derive(Debug, Clone)]
pub struct CurrentUser {
    pub user_id: UserId,
    pub session: CurrentSession,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurrentTenant {
    pub user_id: UserId,
    pub tenant: TenantId,
    pub role: MembershipRole,
}

#[derive(Debug, Clone)]
pub struct RecentUser(pub CurrentUser);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecentTenant(pub CurrentTenant);

pub const REAUTH_REQUIRED: AppError = AppError::Denied {
    code: "reauth_required",
};

pub fn require_fresh(info: &SessionInfo, now: SystemTime) -> Result<(), AppError> {
    if is_fresh(info.authenticated_at, now) {
        Ok(())
    } else {
        Err(REAUTH_REQUIRED)
    }
}

pub fn cookie_token(headers: &HeaderMap, state: &AppState) -> Option<Token> {
    read_cookie(headers, session_name(&state.settings)).and_then(Token::decode)
}

pub async fn current_session(
    headers: &HeaderMap,
    state: &AppState,
) -> Result<Option<CurrentSession>, AppError> {
    let (Some(db), Some(token)) = (&state.db, cookie_token(headers, state)) else {
        return Ok(None);
    };
    let info = resolve_session(db, &token).await?;
    Ok(info.map(|info| CurrentSession { token, info }))
}

impl FromRequestParts<AppState> for CurrentSession {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        current_session(&parts.headers, state)
            .await?
            .ok_or(ApiError(AppError::Unauthorized))
    }
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let session = CurrentSession::from_request_parts(parts, state).await?;
        Ok(CurrentUser {
            user_id: session.info.user_id,
            session,
        })
    }
}

async fn membership_role(
    db: &Db,
    tenant: TenantId,
    user: UserId,
) -> Result<Option<String>, AppError> {
    let mut tx = db.tenant_tx(tenant).await?;
    let role = sqlx::query_scalar(
        "SELECT role FROM memberships WHERE organization_id = $1 AND user_id = $2",
    )
    .bind(tenant.as_uuid())
    .bind(user.as_uuid())
    .fetch_optional(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(role)
}

async fn tenant_of(session: &CurrentSession, state: &AppState) -> Result<CurrentTenant, AppError> {
    let tenant = session
        .info
        .active_organization_id
        .ok_or(AppError::Denied {
            code: "no_active_organization",
        })?;
    let db = state.db.as_ref().ok_or(AppError::Unauthorized)?;
    let user_id = session.info.user_id;
    let role = membership_role(db, tenant, user_id)
        .await?
        .ok_or(AppError::Forbidden)?;
    Ok(CurrentTenant {
        user_id,
        tenant,
        role: role.parse()?,
    })
}

impl FromRequestParts<AppState> for CurrentTenant {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let session = CurrentSession::from_request_parts(parts, state).await?;
        Ok(tenant_of(&session, state).await?)
    }
}

impl FromRequestParts<AppState> for RecentUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let user = CurrentUser::from_request_parts(parts, state).await?;
        require_fresh(&user.session.info, SystemTime::now())?;
        Ok(RecentUser(user))
    }
}

impl FromRequestParts<AppState> for RecentTenant {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let session = CurrentSession::from_request_parts(parts, state).await?;
        let tenant = tenant_of(&session, state).await?;
        require_fresh(&session.info, SystemTime::now())?;
        Ok(RecentTenant(tenant))
    }
}
