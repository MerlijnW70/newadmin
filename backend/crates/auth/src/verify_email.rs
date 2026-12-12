use std::time::Duration;

use db::{Db, DbError};
use kernel::{AppError, UserId};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::account_mail::{MailKind, MailSetup, enqueue, user_locale};
use crate::account_mail_text::{verify_email as verify_text, verify_link};
use crate::codes::{EMAIL_ALREADY_VERIFIED, EMAIL_NOT_VERIFIED, TOKEN_INVALID};
use crate::events::{EventContext, EventKind, record_event};
use crate::throttle::{LoginPath, is_blocked, record_failure_in};
use crate::token::Token;

pub const VERIFY_TTL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    VerifyEmail,
    PasswordReset,
}

impl Purpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Purpose::VerifyEmail => "verify_email",
            Purpose::PasswordReset => "password_reset",
        }
    }
}

pub fn token_invalid() -> AppError {
    AppError::BadRequest {
        code: TOKEN_INVALID,
        message: "The link is invalid or has expired".into(),
    }
}

pub async fn drop_unused(
    conn: &mut PgConnection,
    user: UserId,
    purpose: Purpose,
) -> Result<(), AppError> {
    sqlx::query(
        "DELETE FROM account_tokens WHERE user_id = $1 AND purpose = $2 AND used_at IS NULL",
    )
    .bind(user.as_uuid())
    .bind(purpose.as_str())
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

pub async fn store_token(
    conn: &mut PgConnection,
    user: UserId,
    purpose: Purpose,
    hash: &[u8; 32],
    ttl: Duration,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO account_tokens (token_hash, user_id, purpose, email, expires_at) \
         SELECT $1, id, $3, email, now() + make_interval(secs => $4) FROM users WHERE id = $2",
    )
    .bind(hash.as_slice())
    .bind(user.as_uuid())
    .bind(purpose.as_str())
    .bind(ttl.as_secs_f64())
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

pub async fn consume(
    conn: &mut PgConnection,
    token: &str,
    purpose: Purpose,
) -> Result<UserId, AppError> {
    let token = Token::decode(token).ok_or_else(token_invalid)?;
    let user: Option<Uuid> = sqlx::query_scalar(
        "UPDATE account_tokens t SET used_at = now() FROM users u \
         WHERE t.token_hash = $1 AND t.purpose = $2 AND t.used_at IS NULL \
           AND t.expires_at > now() AND u.id = t.user_id AND u.email = t.email \
         RETURNING t.user_id",
    )
    .bind(token.hash().as_slice())
    .bind(purpose.as_str())
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    user.map(UserId::from_uuid).ok_or_else(token_invalid)
}

pub async fn queue_verification(
    conn: &mut PgConnection,
    setup: MailSetup<'_>,
    user: UserId,
) -> Result<Uuid, AppError> {
    let purpose = Purpose::VerifyEmail;
    drop_unused(&mut *conn, user, purpose).await?;
    let token = Token::generate();
    store_token(&mut *conn, user, purpose, &token.hash(), VERIFY_TTL).await?;
    let locale = user_locale(&mut *conn, user).await?;
    let text = verify_text(locale, &verify_link(setup.origin, &token));
    enqueue(conn, setup.key, user, MailKind::VerifyEmail, &text).await
}

pub async fn verify_email(db: &Db, token: &str, context: &EventContext) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    let user = consume(tx.conn(), token, Purpose::VerifyEmail).await?;
    sqlx::query(
        "UPDATE users SET email_verified_at = coalesce(email_verified_at, now()) WHERE id = $1",
    )
    .bind(user.as_uuid())
    .execute(tx.conn())
    .await
    .map_err(DbError::from)?;
    record_event(tx.conn(), EventKind::EmailVerified, Some(user), context).await?;
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn verified_in(conn: &mut PgConnection, user: UserId) -> Result<bool, AppError> {
    let verified =
        sqlx::query_scalar("SELECT email_verified_at IS NOT NULL FROM users WHERE id = $1")
            .bind(user.as_uuid())
            .fetch_one(conn)
            .await
            .map_err(DbError::from)?;
    Ok(verified)
}

pub async fn email_verified(db: &Db, user: UserId) -> Result<bool, AppError> {
    let mut tx = db.system_tx().await?;
    let verified = verified_in(tx.conn(), user).await?;
    tx.commit().await?;
    Ok(verified)
}

pub fn email_not_verified() -> AppError {
    AppError::Denied {
        code: EMAIL_NOT_VERIFIED,
    }
}

pub async fn require_verified(
    conn: &mut PgConnection,
    user: UserId,
    mail: Option<MailSetup<'_>>,
    context: &EventContext,
) -> Result<(), AppError> {
    let Some(setup) = mail else {
        return Ok(());
    };
    if verified_in(&mut *conn, user).await? {
        return Ok(());
    }
    let path = LoginPath::VerifyResend(user);
    if !is_blocked(&mut *conn, path).await? {
        record_failure_in(&mut *conn, path).await?;
        queue_verification(&mut *conn, setup, user).await?;
    }
    record_event(conn, EventKind::SigninUnverified, Some(user), context).await?;
    Err(email_not_verified())
}

pub async fn resend_verification(
    db: &Db,
    setup: Option<MailSetup<'_>>,
    user: UserId,
) -> Result<(), AppError> {
    let setup = setup.ok_or(AppError::Unavailable)?;
    let mut tx = db.system_tx().await?;
    if verified_in(tx.conn(), user).await? {
        return Err(AppError::Conflict {
            code: EMAIL_ALREADY_VERIFIED,
            message: "Email address is already verified".into(),
        });
    }
    let path = LoginPath::VerifyResend(user);
    if is_blocked(tx.conn(), path).await? {
        return Err(AppError::RateLimited);
    }
    record_failure_in(tx.conn(), path).await?;
    queue_verification(tx.conn(), setup, user).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verification_tokens_live_a_day() {
        assert_eq!(VERIFY_TTL.as_secs(), 86_400);
        assert_eq!(Purpose::VerifyEmail.as_str(), "verify_email");
        assert_eq!(Purpose::PasswordReset.as_str(), "password_reset");
    }

    #[test]
    fn unverified_sign_ins_are_denied() {
        let error = email_not_verified();
        assert_eq!(error.status_code(), 403);
        assert_eq!(error.code(), "email_not_verified");
        assert_eq!(
            error,
            AppError::Denied {
                code: EMAIL_NOT_VERIFIED
            }
        );
    }

    #[test]
    fn invalid_tokens_are_one_bad_request() {
        let error = token_invalid();
        assert_eq!(error.status_code(), 400);
        assert_eq!(error.code(), "token_invalid");
        assert_eq!(
            error,
            AppError::BadRequest {
                code: TOKEN_INVALID,
                message: "The link is invalid or has expired".into(),
            }
        );
    }
}
