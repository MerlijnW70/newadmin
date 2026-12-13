use std::time::Duration;

use config::DataKey;
use db::{Db, DbError};
use kernel::Code;
use kernel::{AppError, FieldError, UserId};
use sqlx::PgConnection;

use crate::codes::{CURRENT_PASSWORD_INVALID, MFA_CODE_INVALID, MFA_CODE_REQUIRED};
use crate::events::{EventContext, EventKind, record_event};
use crate::mfa::{check_factor, unavailable};
use crate::mfa_login::totp_enabled;
use crate::password::verify_password;
use crate::throttle::{LoginPath, Reservation, clear_success, release, reserve_in};
use crate::token::Token;

pub const STEP_UP_WINDOW: Duration = Duration::from_secs(10 * 60);

fn invalid(field: &str, code: Code, message: &str) -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: field.into(),
            code,
            detail: None,
            message: message.into(),
        }],
    }
}

fn wrong_password() -> AppError {
    invalid(
        "current_password",
        CURRENT_PASSWORD_INVALID,
        "Current password is incorrect",
    )
}

fn code_required() -> AppError {
    invalid("code", MFA_CODE_REQUIRED, "A two-factor code is required")
}

fn wrong_code() -> AppError {
    invalid("code", MFA_CODE_INVALID, "The code is not valid")
}

async fn reserve_attempt(
    db: &Db,
    user: UserId,
    ctx: &EventContext,
) -> Result<Reservation, AppError> {
    let mut tx = db.system_tx().await?;
    let Some(reservation) = reserve_in(tx.conn(), LoginPath::Reauth(user)).await? else {
        record_event(tx.conn(), EventKind::LoginThrottled, Some(user), ctx).await?;
        tx.commit().await?;
        return Err(AppError::RateLimited);
    };
    tx.commit().await?;
    Ok(reservation)
}

async fn stored_hash(db: &Db, user: UserId) -> Result<String, AppError> {
    let mut tx = db.system_tx().await?;
    let stored: Option<String> =
        sqlx::query_scalar("SELECT password_hash FROM user_credentials WHERE user_id = $1")
            .bind(user.as_uuid())
            .fetch_optional(tx.conn())
            .await
            .map_err(DbError::from)?;
    tx.commit().await?;
    stored.ok_or(AppError::Unauthorized)
}

async fn record_failure(db: &Db, user: UserId, ctx: &EventContext) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    record_event(tx.conn(), EventKind::ReauthFailed, Some(user), ctx).await?;
    tx.commit().await?;
    Ok(())
}

async fn second_factor(
    conn: &mut PgConnection,
    key: Option<&DataKey>,
    user: UserId,
    code: Option<String>,
) -> Result<Option<AppError>, AppError> {
    if !totp_enabled(&mut *conn, user).await? {
        return Ok(None);
    }
    let Some(code) = code.filter(|code| !code.trim().is_empty()) else {
        return Ok(Some(code_required()));
    };
    let Some(key) = key else {
        return Ok(Some(unavailable()));
    };
    match check_factor(conn, key, user, &code).await? {
        Some(_) => Ok(None),
        None => Ok(Some(wrong_code())),
    }
}

async fn refresh(
    conn: &mut PgConnection,
    user: UserId,
    session_token: &Token,
    ctx: &EventContext,
) -> Result<(), AppError> {
    let refreshed = sqlx::query(
        "UPDATE sessions SET authenticated_at = now() WHERE token_hash = $1 AND user_id = $2",
    )
    .bind(session_token.hash().as_slice())
    .bind(user.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(DbError::from)?
    .rows_affected();
    if refreshed == 0 {
        return Err(AppError::Unauthorized);
    }
    clear_success(&mut *conn, LoginPath::Reauth(user)).await?;
    record_event(conn, EventKind::Reauthenticated, Some(user), ctx).await
}

pub async fn reauthenticate(
    db: &Db,
    key: Option<&DataKey>,
    user: UserId,
    session_token: &Token,
    password: &str,
    code: Option<String>,
    ctx: &EventContext,
) -> Result<(), AppError> {
    let reservation = reserve_attempt(db, user, ctx).await?;
    let stored = match stored_hash(db, user).await {
        Ok(stored) => stored,
        Err(error) => {
            release(db, &reservation).await?;
            return Err(error);
        }
    };
    if !verify_password(password.to_string(), stored).await? {
        record_failure(db, user, ctx).await?;
        return Err(wrong_password());
    }
    let mut tx = db.system_tx().await?;
    if let Some(rejection) = second_factor(tx.conn(), key, user, code).await? {
        tx.rollback().await?;
        record_failure(db, user, ctx).await?;
        return Err(rejection);
    }
    refresh(tx.conn(), user, session_token, ctx).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_is_ten_minutes() {
        assert_eq!(STEP_UP_WINDOW.as_secs(), 600);
    }
}
