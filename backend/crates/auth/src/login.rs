use db::{Db, DbError};
use kernel::{AppError, TenantId, UserId};
use uuid::Uuid;

use crate::password::{DUMMY_HASH, verify_password};
use crate::session::{NewSession, create_session};
use crate::throttle::{check_login_allowed, clear_email, record_failure};

#[derive(Debug)]
pub struct LoginResult {
    pub user_id: UserId,
    pub active_organization_id: Option<TenantId>,
    pub session: NewSession,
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

async fn oldest_organization(db: &Db, user: Uuid) -> Result<Option<TenantId>, AppError> {
    let mut tx = db.system_tx().await?;
    let org: Option<Uuid> = sqlx::query_scalar(
        "SELECT organization_id FROM memberships WHERE user_id = $1 \
         ORDER BY created_at, organization_id LIMIT 1",
    )
    .bind(user)
    .fetch_optional(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(org.map(TenantId::from_uuid))
}

pub async fn login(
    db: &Db,
    email: &str,
    password: &str,
    ip: &str,
) -> Result<LoginResult, AppError> {
    check_login_allowed(db, email, ip).await?;
    let account = find_account(db, email).await?;
    let stored = account
        .as_ref()
        .map_or_else(|| DUMMY_HASH.to_string(), |(_, hash)| hash.clone());
    let verified = verify_password(password.to_string(), stored).await?;
    let user = match account {
        Some((user, _)) if verified => user,
        _ => {
            record_failure(db, email, ip).await?;
            return Err(AppError::Unauthorized);
        }
    };
    clear_email(db, email).await?;
    let active_organization_id = oldest_organization(db, user).await?;
    let user_id = UserId::from_uuid(user);
    let session = create_session(db, user_id, active_organization_id).await?;
    Ok(LoginResult {
        user_id,
        active_organization_id,
        session,
    })
}
