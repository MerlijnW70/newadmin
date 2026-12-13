use std::net::IpAddr;

use db::{Db, DbError};
use kernel::{AppError, TenantId, UserId};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::account_mail::{MailSetup, queue_login_alert};
use crate::codes::MFA_REQUIRED;
use crate::device::{check_device, issue_device, owns_device};
use crate::events::{EventContext, EventKind, prune_if_due, record_event};
use crate::mfa_login::{issue_challenge, totp_enabled};
use crate::password::{DUMMY_HASH, hash_password, needs_rehash, verify_password};
use crate::session::{NewSession, insert_session, revoke_session};
use crate::throttle::{LoginPath, clear_success, release_in, reserve_in};
use crate::token::Token;
use crate::verify_email::require_verified;

#[derive(Debug)]
pub struct LoginInput {
    pub email: String,
    pub password: String,
    pub ip: IpAddr,
    pub user_agent: Option<String>,
    pub device: Option<Token>,
}

#[derive(Debug)]
pub struct LoginResult {
    pub user_id: UserId,
    pub active_organization_id: Option<TenantId>,
    pub session: NewSession,
    pub device: Option<Token>,
}

#[derive(Debug)]
pub enum LoginOutcome {
    SignedIn(LoginResult),
    MfaRequired { challenge: Token, user: UserId },
}

impl LoginOutcome {
    pub fn signed_in(self) -> Result<LoginResult, AppError> {
        match self {
            LoginOutcome::SignedIn(result) => Ok(result),
            LoginOutcome::MfaRequired { .. } => {
                Err(AppError::Unauthenticated { code: MFA_REQUIRED })
            }
        }
    }
}

async fn find_account(db: &Db, email: &str) -> Result<Option<(Uuid, String)>, AppError> {
    let mut tx = db.system_tx().await?;
    let account = sqlx::query_as(
        "SELECT u.id, c.password_hash FROM users u \
         JOIN user_credentials c ON c.user_id = u.id \
         WHERE u.email = $1 AND u.disabled_at IS NULL",
    )
    .bind(email.trim().to_lowercase())
    .fetch_optional(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(account)
}

pub(crate) async fn oldest_organization(
    conn: &mut PgConnection,
    user: UserId,
) -> Result<Option<TenantId>, AppError> {
    let org: Option<Uuid> = sqlx::query_scalar(
        "SELECT organization_id FROM memberships WHERE user_id = $1 \
         ORDER BY seq, organization_id LIMIT 1",
    )
    .bind(user.as_uuid())
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    Ok(org.map(TenantId::from_uuid))
}

async fn trusted_user(db: &Db, input: &LoginInput) -> Result<Option<UserId>, AppError> {
    let Some(token) = &input.device else {
        return Ok(None);
    };
    let mut tx = db.system_tx().await?;
    let user = check_device(tx.conn(), token, &input.email).await?;
    tx.commit().await?;
    Ok(user)
}

async fn store_hash(conn: &mut PgConnection, user: UserId, hash: &str) -> Result<(), AppError> {
    sqlx::query(
        "UPDATE user_credentials SET password_hash = $2, updated_at = now() WHERE user_id = $1",
    )
    .bind(user.as_uuid())
    .bind(hash)
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

pub async fn login(
    db: &Db,
    mail: Option<MailSetup<'_>>,
    input: LoginInput,
) -> Result<LoginOutcome, AppError> {
    prune_if_due(db).await?;
    let trusted = trusted_user(db, &input).await?;
    let path = match (&input.device, trusted) {
        (Some(token), Some(_)) => LoginPath::Device(token),
        _ => LoginPath::Open {
            email: &input.email,
            ip: input.ip,
        },
    };
    let context = EventContext::new(input.ip, input.user_agent.as_deref(), trusted.is_some());
    let mut tx = db.system_tx().await?;
    let Some(reservation) = reserve_in(tx.conn(), path).await? else {
        record_event(tx.conn(), EventKind::LoginThrottled, trusted, &context).await?;
        tx.commit().await?;
        return Err(AppError::RateLimited);
    };
    tx.commit().await?;
    let account = find_account(db, &input.email).await?;
    let stored = account
        .as_ref()
        .map_or_else(|| DUMMY_HASH.to_string(), |(_, hash)| hash.clone());
    let verified = verify_password(input.password.clone(), stored.clone()).await?;
    let user = match account {
        Some((user, _)) if verified => UserId::from_uuid(user),
        account => {
            let known = account.map(|(user, _)| UserId::from_uuid(user));
            let mut tx = db.system_tx().await?;
            record_event(tx.conn(), EventKind::LoginFailed, known, &context).await?;
            tx.commit().await?;
            return Err(AppError::Unauthorized);
        }
    };
    let mut tx = db.system_tx().await?;
    release_in(tx.conn(), &reservation).await?;
    let gate = require_verified(tx.conn(), user, mail, &context).await;
    tx.commit().await?;
    gate?;
    let rehashed = if needs_rehash(&stored) {
        Some(hash_password(input.password.clone()).await?)
    } else {
        None
    };
    let mut tx = db.system_tx().await?;
    clear_success(tx.conn(), path).await?;
    if let Some(hash) = rehashed {
        store_hash(tx.conn(), user, &hash).await?;
        record_event(tx.conn(), EventKind::PasswordRehashed, Some(user), &context).await?;
    }
    if totp_enabled(tx.conn(), user).await? {
        let device_hash = trusted.and(input.device.as_ref()).map(Token::hash);
        let challenge = issue_challenge(tx.conn(), user, &context, device_hash).await?;
        tx.commit().await?;
        return Ok(LoginOutcome::MfaRequired { challenge, user });
    }
    let active_organization_id = oldest_organization(tx.conn(), user).await?;
    let (device, device_hash) = match (trusted, &input.device) {
        (Some(_), Some(presented)) => (None, presented.hash()),
        _ => {
            let token = issue_device(tx.conn(), user).await?;
            record_event(tx.conn(), EventKind::DeviceTrusted, Some(user), &context).await?;
            if let Some(setup) = mail {
                queue_login_alert(tx.conn(), setup.key, user, &context).await?;
            }
            let hash = token.hash();
            (Some(token), hash)
        }
    };
    let active = active_organization_id;
    let session = insert_session(tx.conn(), user, active, &context, Some(device_hash)).await?;
    record_event(tx.conn(), EventKind::LoginSucceeded, Some(user), &context).await?;
    tx.commit().await?;
    Ok(LoginOutcome::SignedIn(LoginResult {
        user_id: user,
        active_organization_id,
        session,
        device,
    }))
}

pub struct LogoutInput<'a> {
    pub session: &'a Token,
    pub user: UserId,
    pub ip: IpAddr,
    pub user_agent: Option<&'a str>,
    pub device: Option<&'a Token>,
}

pub async fn logout(db: &Db, input: LogoutInput<'_>) -> Result<(), AppError> {
    revoke_session(db, input.session).await?;
    let mut tx = db.system_tx().await?;
    let device = match input.device {
        Some(token) => owns_device(tx.conn(), token, input.user).await?,
        None => false,
    };
    let context = EventContext::new(input.ip, input.user_agent, device);
    record_event(tx.conn(), EventKind::Logout, Some(input.user), &context).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn mark_password_compromised(
    db: &Db,
    user: UserId,
    ctx: &EventContext,
) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    let marked = sqlx::query(
        "UPDATE users SET password_compromised_at = now() \
         WHERE id = $1 AND password_compromised_at IS NULL",
    )
    .bind(user.as_uuid())
    .execute(tx.conn())
    .await
    .map_err(DbError::from)?
    .rows_affected();
    if marked > 0 {
        let kind = EventKind::PasswordBreachDetected;
        record_event(tx.conn(), kind, Some(user), ctx).await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn password_change_required(db: &Db, user: UserId) -> Result<bool, AppError> {
    let mut tx = db.system_tx().await?;
    let required: Option<bool> =
        sqlx::query_scalar("SELECT password_compromised_at IS NOT NULL FROM users WHERE id = $1")
            .bind(user.as_uuid())
            .fetch_optional(tx.conn())
            .await
            .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(required == Some(true))
}
