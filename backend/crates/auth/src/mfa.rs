use std::time::{SystemTime, UNIX_EPOCH};

use config::DataKey;
use db::{Db, DbError, SystemTx};
use kernel::Code;
use kernel::{AppError, FieldError, UserId};
use rand::RngCore;
use rand::rngs::OsRng;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use utoipa::ToSchema;

use crate::codes::{
    CURRENT_PASSWORD_INVALID, MFA_ALREADY_ENABLED, MFA_CODE_INVALID, MFA_NOT_PENDING,
    MFA_UNAVAILABLE,
};
use crate::events::{EventContext, EventKind, record_event};
use crate::password::verify_password;
use crate::sealed::{open, seal};
use crate::throttle::{LoginPath, clear_success, release, reserve, reserve_in};
use crate::totp::{self, SECRET_BYTES};

pub const RECOVERY_CODE_COUNT: usize = 10;
pub const RECOVERY_CODE_BYTES: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct TotpSetup {
    pub secret_base32: String,
    pub otpauth_uri: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct RecoveryCodes {
    pub codes: [String; RECOVERY_CODE_COUNT],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema, sqlx::FromRow)]
pub struct MfaStatus {
    pub enabled: bool,
    pub pending: bool,
    pub recovery_codes_left: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Factor {
    Totp,
    Recovery,
}

pub fn unavailable() -> AppError {
    AppError::ServiceUnavailable {
        code: MFA_UNAVAILABLE,
    }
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

fn invalid_code() -> AppError {
    invalid("code", MFA_CODE_INVALID, "The code is not valid")
}

pub fn current_step() -> i64 {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH);
    totp::step_at(elapsed.unwrap_or_default().as_secs() as i64)
}

pub fn normalize_code(code: &str) -> String {
    code.chars()
        .filter(|c| *c != '-' && *c != ' ')
        .collect::<String>()
        .to_uppercase()
}

pub fn recovery_hash(normalized: &str) -> [u8; 32] {
    Sha256::digest(normalized.as_bytes()).into()
}

fn display_code(raw: &str) -> String {
    let groups: Vec<&str> = [0, 4, 8, 12].iter().map(|at| &raw[*at..*at + 4]).collect();
    groups.join("-")
}

async fn check_totp(
    conn: &mut PgConnection,
    key: &DataKey,
    user: UserId,
    code: &str,
    confirmed: bool,
) -> Result<bool, AppError> {
    let row: Option<(Vec<u8>, Option<i64>)> = sqlx::query_as(
        "SELECT secret_sealed, last_step FROM user_totp \
         WHERE user_id = $1 AND (confirmed_at IS NOT NULL) = $2 FOR UPDATE",
    )
    .bind(user.as_uuid())
    .bind(confirmed)
    .fetch_optional(&mut *conn)
    .await
    .map_err(DbError::from)?;
    let Some((sealed, last_step)) = row else {
        return Ok(false);
    };
    let secret: [u8; SECRET_BYTES] = open(key, user, &sealed)?
        .try_into()
        .map_err(|_| AppError::Internal("stored totp secret has the wrong length".into()))?;
    let Some(step) = totp::verify(&secret, code, current_step(), last_step) else {
        return Ok(false);
    };
    sqlx::query(
        "UPDATE user_totp SET last_step = $2, confirmed_at = coalesce(confirmed_at, now()) \
         WHERE user_id = $1",
    )
    .bind(user.as_uuid())
    .bind(step)
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(true)
}

async fn use_recovery_code(
    conn: &mut PgConnection,
    user: UserId,
    normalized: &str,
) -> Result<bool, AppError> {
    let used = sqlx::query(
        "UPDATE recovery_codes SET used_at = now() \
         WHERE user_id = $1 AND code_hash = $2 AND used_at IS NULL",
    )
    .bind(user.as_uuid())
    .bind(recovery_hash(normalized).as_slice())
    .execute(conn)
    .await
    .map_err(DbError::from)?
    .rows_affected();
    Ok(used == 1)
}

pub async fn check_factor(
    conn: &mut PgConnection,
    key: &DataKey,
    user: UserId,
    code: &str,
) -> Result<Option<Factor>, AppError> {
    let code = normalize_code(code);
    if check_totp(&mut *conn, key, user, &code, true).await? {
        return Ok(Some(Factor::Totp));
    }
    if use_recovery_code(conn, user, &code).await? {
        return Ok(Some(Factor::Recovery));
    }
    Ok(None)
}

pub async fn record_code_failure(
    conn: &mut PgConnection,
    user: UserId,
    ctx: &EventContext,
) -> Result<(), AppError> {
    record_event(conn, EventKind::MfaFailed, Some(user), ctx).await
}

async fn reject_code(
    mut tx: SystemTx<'_>,
    user: UserId,
    ctx: &EventContext,
) -> Result<AppError, AppError> {
    record_code_failure(tx.conn(), user, ctx).await?;
    tx.commit().await?;
    Ok(invalid_code())
}

async fn guarded<'a>(db: &'a Db, user: UserId) -> Result<SystemTx<'a>, AppError> {
    let mut tx = db.system_tx().await?;
    if reserve_in(tx.conn(), LoginPath::Mfa(user)).await?.is_none() {
        return Err(AppError::RateLimited);
    }
    Ok(tx)
}

async fn succeed(
    mut tx: SystemTx<'_>,
    user: UserId,
    kind: EventKind,
    ctx: &EventContext,
) -> Result<(), AppError> {
    clear_success(tx.conn(), LoginPath::Mfa(user)).await?;
    record_event(tx.conn(), kind, Some(user), ctx).await?;
    tx.commit().await?;
    Ok(())
}

async fn replace_codes(conn: &mut PgConnection, user: UserId) -> Result<RecoveryCodes, AppError> {
    sqlx::query("DELETE FROM recovery_codes WHERE user_id = $1")
        .bind(user.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(DbError::from)?;
    let raw: [String; RECOVERY_CODE_COUNT] = std::array::from_fn(|_| {
        let mut bytes = [0u8; RECOVERY_CODE_BYTES];
        OsRng.fill_bytes(&mut bytes);
        totp::base32_encode(&bytes)
    });
    for code in &raw {
        sqlx::query("INSERT INTO recovery_codes (user_id, code_hash) VALUES ($1, $2)")
            .bind(user.as_uuid())
            .bind(recovery_hash(code).as_slice())
            .execute(&mut *conn)
            .await
            .map_err(DbError::from)?;
    }
    Ok(RecoveryCodes {
        codes: raw.map(|code| display_code(&code)),
    })
}

pub async fn start_totp(
    db: &Db,
    key: Option<&DataKey>,
    user: UserId,
    issuer: &str,
) -> Result<TotpSetup, AppError> {
    let key = key.ok_or_else(unavailable)?;
    let secret = totp::generate_secret();
    let sealed = seal(key, user, &secret)?;
    let mut tx = db.system_tx().await?;
    let stored = sqlx::query(
        "INSERT INTO user_totp (user_id, secret_sealed) VALUES ($1, $2) \
         ON CONFLICT (user_id) DO UPDATE \
         SET secret_sealed = EXCLUDED.secret_sealed, last_step = NULL, created_at = now() \
         WHERE user_totp.confirmed_at IS NULL",
    )
    .bind(user.as_uuid())
    .bind(&sealed)
    .execute(tx.conn())
    .await
    .map_err(DbError::from)?
    .rows_affected();
    if stored == 0 {
        return Err(AppError::Conflict {
            code: MFA_ALREADY_ENABLED,
            message: "Two-factor authentication is already enabled".into(),
        });
    }
    let email: String = sqlx::query_scalar("SELECT email FROM users WHERE id = $1")
        .bind(user.as_uuid())
        .fetch_one(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(TotpSetup {
        secret_base32: totp::base32_encode(&secret),
        otpauth_uri: totp::otpauth_uri(issuer, &email, &secret),
    })
}

pub async fn confirm_totp(
    db: &Db,
    key: Option<&DataKey>,
    user: UserId,
    code: &str,
    ctx: &EventContext,
) -> Result<RecoveryCodes, AppError> {
    let key = key.ok_or_else(unavailable)?;
    let mut tx = guarded(db, user).await?;
    let pending: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM user_totp WHERE user_id = $1 AND confirmed_at IS NULL)",
    )
    .bind(user.as_uuid())
    .fetch_one(tx.conn())
    .await
    .map_err(DbError::from)?;
    if !pending {
        return Err(AppError::Conflict {
            code: MFA_NOT_PENDING,
            message: "No two-factor setup is waiting for confirmation".into(),
        });
    }
    if !check_totp(tx.conn(), key, user, &normalize_code(code), false).await? {
        return Err(reject_code(tx, user, ctx).await?);
    }
    let codes = replace_codes(tx.conn(), user).await?;
    succeed(tx, user, EventKind::MfaEnabled, ctx).await?;
    Ok(codes)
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

pub async fn disable_totp(
    db: &Db,
    key: Option<&DataKey>,
    user: UserId,
    password: &str,
    code: &str,
    ctx: &EventContext,
) -> Result<(), AppError> {
    let key = key.ok_or_else(unavailable)?;
    let reservation = reserve(db, LoginPath::Mfa(user)).await?;
    let stored = match stored_hash(db, user).await {
        Ok(stored) => stored,
        Err(error) => {
            release(db, &reservation).await?;
            return Err(error);
        }
    };
    if !verify_password(password.to_string(), stored).await? {
        let mut tx = db.system_tx().await?;
        record_code_failure(tx.conn(), user, ctx).await?;
        tx.commit().await?;
        return Err(invalid(
            "current_password",
            CURRENT_PASSWORD_INVALID,
            "Current password is incorrect",
        ));
    }
    let mut tx = db.system_tx().await?;
    if check_factor(tx.conn(), key, user, code).await?.is_none() {
        return Err(reject_code(tx, user, ctx).await?);
    }
    for sql in [
        "DELETE FROM user_totp WHERE user_id = $1",
        "DELETE FROM recovery_codes WHERE user_id = $1",
    ] {
        sqlx::query(sql)
            .bind(user.as_uuid())
            .execute(tx.conn())
            .await
            .map_err(DbError::from)?;
    }
    succeed(tx, user, EventKind::MfaDisabled, ctx).await
}

pub async fn regenerate_recovery_codes(
    db: &Db,
    key: Option<&DataKey>,
    user: UserId,
    code: &str,
    ctx: &EventContext,
) -> Result<RecoveryCodes, AppError> {
    let key = key.ok_or_else(unavailable)?;
    let mut tx = guarded(db, user).await?;
    if !check_totp(tx.conn(), key, user, &normalize_code(code), true).await? {
        return Err(reject_code(tx, user, ctx).await?);
    }
    let codes = replace_codes(tx.conn(), user).await?;
    succeed(tx, user, EventKind::RecoveryCodesRegenerated, ctx).await?;
    Ok(codes)
}

pub async fn mfa_status(db: &Db, user: UserId) -> Result<MfaStatus, AppError> {
    let mut tx = db.system_tx().await?;
    let status = sqlx::query_as(
        "SELECT \
             EXISTS (SELECT 1 FROM user_totp WHERE user_id = $1 AND confirmed_at IS NOT NULL) \
                 AS enabled, \
             EXISTS (SELECT 1 FROM user_totp WHERE user_id = $1 AND confirmed_at IS NULL) \
                 AS pending, \
             (SELECT count(*) FROM recovery_codes WHERE user_id = $1 AND used_at IS NULL) \
                 AS recovery_codes_left",
    )
    .bind(user.as_uuid())
    .fetch_one(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(status)
}
