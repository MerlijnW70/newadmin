use std::time::Duration;

use db::{Db, DbError};
use kernel::Code;
use kernel::{AppError, UserId};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::account_mail::{MailKind, MailSetup, enqueue, queue_password_changed, user_locale};
use crate::account_mail_text::{password_reset as reset_text, reset_link};
use crate::events::{EventContext, EventKind, record_cli_event, record_event};
use crate::password::hash_password;
use crate::screening::{PasswordContext, PasswordPolicy};
use crate::signup::normalize_email;
use crate::throttle::{LoginPath, is_blocked, record_failure_in};
use crate::token::Token;
use crate::verify_email::{Purpose, consume, drop_unused, store_token, token_invalid, verified_in};

pub const RESET_TTL: Duration = Duration::from_secs(30 * 60);
pub const ACCOUNT_NOT_FOUND: Code = Code::new("account_not_found");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminReset {
    pub link: String,
    pub expires_at: String,
}

pub fn account_not_found() -> AppError {
    AppError::BadRequest {
        code: ACCOUNT_NOT_FOUND,
        message: "no account for that address".into(),
    }
}

async fn active_user(conn: &mut PgConnection, email: &str) -> Result<Option<UserId>, AppError> {
    let user: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM users WHERE email = $1 AND disabled_at IS NULL")
            .bind(email)
            .fetch_optional(conn)
            .await
            .map_err(DbError::from)?;
    Ok(user.map(UserId::from_uuid))
}

async fn queue_reset(
    conn: &mut PgConnection,
    setup: MailSetup<'_>,
    user: UserId,
    token: &Token,
    hash: &[u8; 32],
) -> Result<Uuid, AppError> {
    drop_unused(&mut *conn, user, Purpose::PasswordReset).await?;
    store_token(&mut *conn, user, Purpose::PasswordReset, hash, RESET_TTL).await?;
    let locale = user_locale(&mut *conn, user).await?;
    let text = reset_text(locale, &reset_link(setup.origin, token));
    enqueue(conn, setup.key, user, MailKind::PasswordReset, &text).await
}

pub async fn request_reset(
    db: &Db,
    setup: Option<MailSetup<'_>>,
    email: &str,
    context: &EventContext,
) -> Result<(), AppError> {
    let token = Token::generate();
    let hash = token.hash();
    let normalized = normalize_email(email);
    let key = normalized.as_deref().unwrap_or(email);
    let path = LoginPath::Reset {
        email: key,
        ip: context.ip,
    };
    let mut tx = db.system_tx().await?;
    if is_blocked(tx.conn(), path).await? {
        tx.rollback().await?;
        return Ok(());
    }
    record_failure_in(tx.conn(), path).await?;
    let user = match &normalized {
        Some(email) => active_user(tx.conn(), email).await?,
        None => None,
    };
    if let (Some(user), Some(setup)) = (user, setup) {
        queue_reset(tx.conn(), setup, user, &token, &hash).await?;
        let kind = EventKind::PasswordResetRequested;
        record_event(tx.conn(), kind, Some(user), context).await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn token_expiry(conn: &mut PgConnection, hash: &[u8; 32]) -> Result<String, AppError> {
    let expires_at = sqlx::query_scalar(
        "SELECT to_char(expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') \
         FROM account_tokens WHERE token_hash = $1",
    )
    .bind(hash.as_slice())
    .fetch_one(conn)
    .await
    .map_err(DbError::from)?;
    Ok(expires_at)
}

pub async fn issue_admin_reset(db: &Db, email: &str, origin: &str) -> Result<AdminReset, AppError> {
    let email = normalize_email(email).ok_or_else(account_not_found)?;
    let token = Token::generate();
    let hash = token.hash();
    let mut tx = db.system_tx().await?;
    let Some(user) = active_user(tx.conn(), &email).await? else {
        tx.rollback().await?;
        return Err(account_not_found());
    };
    drop_unused(tx.conn(), user, Purpose::PasswordReset).await?;
    store_token(tx.conn(), user, Purpose::PasswordReset, &hash, RESET_TTL).await?;
    let expires_at = token_expiry(tx.conn(), &hash).await?;
    let kind = EventKind::PasswordResetIssuedByAdmin;
    record_cli_event(tx.conn(), kind, user).await?;
    tx.commit().await?;
    Ok(AdminReset {
        link: reset_link(origin, &token),
        expires_at,
    })
}

async fn token_owner(db: &Db, token: &str) -> Result<UserId, AppError> {
    let token = Token::decode(token).ok_or_else(token_invalid)?;
    let mut tx = db.system_tx().await?;
    let user: Option<Uuid> = sqlx::query_scalar(
        "SELECT t.user_id FROM account_tokens t JOIN users u ON u.id = t.user_id \
         WHERE t.token_hash = $1 AND t.purpose = $2 AND t.used_at IS NULL \
           AND t.expires_at > now() AND u.email = t.email",
    )
    .bind(token.hash().as_slice())
    .bind(Purpose::PasswordReset.as_str())
    .fetch_optional(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    user.map(UserId::from_uuid).ok_or_else(token_invalid)
}

async fn password_context(db: &Db, user: UserId) -> Result<PasswordContext, AppError> {
    let mut tx = db.system_tx().await?;
    let (email, display_name): (String, String) =
        sqlx::query_as("SELECT email, display_name FROM users WHERE id = $1")
            .bind(user.as_uuid())
            .fetch_one(tx.conn())
            .await
            .map_err(DbError::from)?;
    let organization_names: Vec<String> = sqlx::query_scalar(
        "SELECT o.name FROM memberships m JOIN organizations o ON o.id = m.organization_id \
         WHERE m.user_id = $1 ORDER BY o.name",
    )
    .bind(user.as_uuid())
    .fetch_all(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(PasswordContext {
        email,
        display_name,
        organization_names,
    })
}

async fn apply(conn: &mut PgConnection, user: UserId, hash: &str) -> Result<(), AppError> {
    let id = user.as_uuid();
    sqlx::query(
        "UPDATE user_credentials SET password_hash = $2, updated_at = now() WHERE user_id = $1",
    )
    .bind(id)
    .bind(hash)
    .execute(&mut *conn)
    .await
    .map_err(DbError::from)?;
    sqlx::query(
        "UPDATE users SET password_compromised_at = NULL, \
         email_verified_at = coalesce(email_verified_at, now()) WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *conn)
    .await
    .map_err(DbError::from)?;
    for sql in [
        "DELETE FROM sessions WHERE user_id = $1",
        "DELETE FROM trusted_devices WHERE user_id = $1",
    ] {
        sqlx::query(sql)
            .bind(id)
            .execute(&mut *conn)
            .await
            .map_err(DbError::from)?;
    }
    drop_unused(conn, user, Purpose::PasswordReset).await
}

const OWN_CREDENTIALS: [&str; 3] = [
    "DELETE FROM passkeys WHERE user_id = $1",
    "DELETE FROM user_totp WHERE user_id = $1",
    "DELETE FROM recovery_codes WHERE user_id = $1",
];

const AGENT_ACCESS: [&str; 2] = [
    "UPDATE agent_tokens t SET revoked_at = coalesce(t.revoked_at, now()) \
     FROM agent_grants g WHERE g.id = t.grant_id AND g.user_id = $1 \
       AND g.revoked_at IS NULL AND t.revoked_at IS NULL",
    "UPDATE agent_grants SET revoked_at = coalesce(revoked_at, now()) \
     WHERE user_id = $1 AND revoked_at IS NULL",
];

async fn reclaim(conn: &mut PgConnection, user: UserId, verified: bool) -> Result<u64, AppError> {
    let credentials = if verified {
        &[][..]
    } else {
        &OWN_CREDENTIALS[..]
    };
    let mut changed = 0;
    for sql in credentials.iter().chain(AGENT_ACCESS.iter()) {
        changed += sqlx::query(sql)
            .bind(user.as_uuid())
            .execute(&mut *conn)
            .await
            .map_err(DbError::from)?
            .rows_affected();
    }
    Ok(changed)
}

pub async fn confirm_reset(
    db: &Db,
    policy: &PasswordPolicy,
    setup: Option<MailSetup<'_>>,
    token: &str,
    new_password: &str,
    context: &EventContext,
) -> Result<(), AppError> {
    let setup = setup.ok_or(AppError::Unavailable)?;
    let owner = token_owner(db, token).await?;
    let password_context = password_context(db, owner).await?;
    if let Some(error) = policy.screen(new_password, &password_context).await? {
        return Err(AppError::Validation {
            fields: vec![error],
        });
    }
    let hash = hash_password(new_password.to_string()).await?;
    let mut tx = db.system_tx().await?;
    let user = consume(tx.conn(), token, Purpose::PasswordReset).await?;
    let verified = verified_in(tx.conn(), user).await?;
    let reclaimed = reclaim(tx.conn(), user, verified).await?;
    apply(tx.conn(), user, &hash).await?;
    record_event(tx.conn(), EventKind::PasswordReset, Some(user), context).await?;
    if reclaimed > 0 {
        record_event(tx.conn(), EventKind::AccountReclaimed, Some(user), context).await?;
    }
    queue_password_changed(tx.conn(), setup.key, user).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_tokens_live_half_an_hour() {
        assert_eq!(RESET_TTL.as_secs(), 1800);
    }

    #[test]
    fn unknown_accounts_have_their_own_code() {
        let expected = AppError::BadRequest {
            code: ACCOUNT_NOT_FOUND,
            message: "no account for that address".into(),
        };
        assert_eq!(account_not_found(), expected);
    }
}
