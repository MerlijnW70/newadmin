use db::{Db, DbError};
use kernel::Code;
use kernel::{AppError, FieldError, UserId};
use sqlx::PgConnection;

use crate::codes::{CURRENT_PASSWORD_INVALID, PASSWORD_UNCHANGED};
use crate::events::{EventContext, EventKind, record_event};
use crate::password::{hash_password, verify_password};
use crate::screening::{PasswordContext, PasswordPolicy};
use crate::throttle::{LoginPath, Reservation, clear_success, release, reserve_in};
use crate::token::Token;

#[derive(Debug)]
pub struct ChangePassword<'a> {
    pub user: UserId,
    pub session_token: &'a Token,
    pub current: String,
    pub new: String,
    pub ctx: EventContext,
}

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

async fn reserve_attempt(db: &Db, input: &ChangePassword<'_>) -> Result<Reservation, AppError> {
    let path = LoginPath::PasswordChange(input.user);
    let mut tx = db.system_tx().await?;
    let Some(reservation) = reserve_in(tx.conn(), path).await? else {
        let kind = EventKind::LoginThrottled;
        record_event(tx.conn(), kind, Some(input.user), &input.ctx).await?;
        tx.commit().await?;
        return Err(AppError::RateLimited);
    };
    tx.commit().await?;
    Ok(reservation)
}

async fn record_wrong_current(db: &Db, input: &ChangePassword<'_>) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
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
    sqlx::query("UPDATE users SET password_compromised_at = NULL WHERE id = $1")
        .bind(user)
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

pub async fn change_password(
    db: &Db,
    policy: &PasswordPolicy,
    input: ChangePassword<'_>,
) -> Result<(), AppError> {
    let reservation = reserve_attempt(db, &input).await?;
    let stored = match stored_hash(db, input.user).await {
        Ok(stored) => stored,
        Err(error) => {
            release(db, &reservation).await?;
            return Err(error);
        }
    };
    if !verify_password(input.current.clone(), stored).await? {
        record_wrong_current(db, &input).await?;
        return Err(invalid(
            "current_password",
            CURRENT_PASSWORD_INVALID,
            "Current password is incorrect",
        ));
    }
    release(db, &reservation).await?;
    let context = password_context(db, input.user).await?;
    if let Some(error) = policy.screen(&input.new, &context).await? {
        return Err(AppError::Validation {
            fields: vec![error],
        });
    }
    if input.new == input.current {
        return Err(invalid(
            "password",
            PASSWORD_UNCHANGED,
            "New password must differ from the current password",
        ));
    }
    let hash = hash_password(input.new.clone()).await?;
    let mut tx = db.system_tx().await?;
    apply(tx.conn(), &input, &hash).await?;
    tx.commit().await?;
    Ok(())
}
