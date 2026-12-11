use db::{Db, DbError};
use kernel::{AppError, FieldError, UserId};
use sqlx::PgConnection;

use crate::events::{EventContext, EventKind, record_event};
use crate::password::{hash_password, validate_password, verify_password};
use crate::throttle::{LoginPath, clear_success, is_blocked, record_failure_in};
use crate::token::Token;

#[derive(Debug)]
pub struct ChangePassword<'a> {
    pub user: UserId,
    pub session_token: &'a Token,
    pub current: String,
    pub new: String,
    pub ctx: EventContext,
}

fn invalid(field: &str, code: &'static str, message: &str) -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: field.into(),
            code,
            message: message.into(),
        }],
    }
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

async fn reject_if_blocked(db: &Db, input: &ChangePassword<'_>) -> Result<(), AppError> {
    let path = LoginPath::PasswordChange(input.user);
    let mut tx = db.system_tx().await?;
    if is_blocked(tx.conn(), path).await? {
        let kind = EventKind::LoginThrottled;
        record_event(tx.conn(), kind, Some(input.user), &input.ctx).await?;
        tx.commit().await?;
        return Err(AppError::RateLimited);
    }
    tx.commit().await?;
    Ok(())
}

async fn record_wrong_current(db: &Db, input: &ChangePassword<'_>) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    record_failure_in(tx.conn(), LoginPath::PasswordChange(input.user)).await?;
    let kind = EventKind::PasswordChangeFailed;
    record_event(tx.conn(), kind, Some(input.user), &input.ctx).await?;
    tx.commit().await?;
    Ok(())
}

async fn apply(
    conn: &mut PgConnection,
    input: &ChangePassword<'_>,
    hash: &str,
) -> Result<(), AppError> {
    let user = input.user.as_uuid();
    let token_hash = input.session_token.hash();
    sqlx::query(
        "UPDATE user_credentials SET password_hash = $2, updated_at = now() WHERE user_id = $1",
    )
    .bind(user)
    .bind(hash)
    .execute(&mut *conn)
    .await
    .map_err(DbError::from)?;
    sqlx::query(
        "DELETE FROM trusted_devices WHERE user_id = $1 AND token_hash IS DISTINCT FROM ( \
             SELECT device_hash FROM sessions WHERE token_hash = $2 AND user_id = $1)",
    )
    .bind(user)
    .bind(token_hash.as_slice())
    .execute(&mut *conn)
    .await
    .map_err(DbError::from)?;
    sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND token_hash <> $2")
        .bind(user)
        .bind(token_hash.as_slice())
        .execute(&mut *conn)
        .await
        .map_err(DbError::from)?;
    clear_success(&mut *conn, LoginPath::PasswordChange(input.user)).await?;
    record_event(
        conn,
        EventKind::PasswordChanged,
        Some(input.user),
        &input.ctx,
    )
    .await
}

pub async fn change_password(db: &Db, input: ChangePassword<'_>) -> Result<(), AppError> {
    reject_if_blocked(db, &input).await?;
    let stored = stored_hash(db, input.user).await?;
    if !verify_password(input.current.clone(), stored).await? {
        record_wrong_current(db, &input).await?;
        return Err(invalid(
            "current_password",
            "current_password_invalid",
            "Current password is incorrect",
        ));
    }
    validate_password(&input.new)?;
    if input.new == input.current {
        return Err(invalid(
            "password",
            "password_unchanged",
            "New password must differ from the current password",
        ));
    }
    let hash = hash_password(input.new.clone()).await?;
    let mut tx = db.system_tx().await?;
    apply(tx.conn(), &input, &hash).await?;
    tx.commit().await?;
    Ok(())
}
