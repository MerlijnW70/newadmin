use std::time::Duration;

use config::DataKey;
use db::{Db, DbError};
use kernel::{AppError, UserId};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::account_mail::queue_login_alert;
use crate::codes::MFA_CODE_INVALID;
use crate::device::issue_device;
use crate::events::{EventContext, EventKind, record_event};
use crate::login::{LoginResult, oldest_organization};
use crate::mfa::{Factor, check_factor, record_code_failure, unavailable};
use crate::session::insert_session;
use crate::throttle::{LoginPath, clear_success, reserve_in};
use crate::token::Token;

pub const CHALLENGE_TTL: Duration = Duration::from_secs(5 * 60);
pub const MAX_CHALLENGE_ATTEMPTS: i32 = 5;

pub(crate) async fn totp_enabled(conn: &mut PgConnection, user: UserId) -> Result<bool, AppError> {
    let enabled = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM user_totp WHERE user_id = $1 AND confirmed_at IS NOT NULL)",
    )
    .bind(user.as_uuid())
    .fetch_one(conn)
    .await
    .map_err(DbError::from)?;
    Ok(enabled)
}

pub(crate) async fn issue_challenge(
    conn: &mut PgConnection,
    user: UserId,
    context: &EventContext,
    device_hash: Option<[u8; 32]>,
) -> Result<Token, AppError> {
    let challenge = Token::generate();
    sqlx::query(
        "INSERT INTO mfa_challenges (token_hash, user_id, device_hash, ip, user_agent, expires_at) \
         VALUES ($1, $2, $3, $4::inet, $5, now() + make_interval(secs => $6))",
    )
    .bind(challenge.hash().as_slice())
    .bind(user.as_uuid())
    .bind(device_hash.as_ref().map(|hash| hash.as_slice()))
    .bind(context.ip.to_string())
    .bind(context.user_agent.as_deref())
    .bind(CHALLENGE_TTL.as_secs_f64())
    .execute(&mut *conn)
    .await
    .map_err(DbError::from)?;
    let kind = EventKind::MfaChallengeIssued;
    record_event(conn, kind, Some(user), context).await?;
    Ok(challenge)
}

async fn delete_challenge(conn: &mut PgConnection, challenge: &Token) -> Result<(), AppError> {
    sqlx::query("DELETE FROM mfa_challenges WHERE token_hash = $1")
        .bind(challenge.hash().as_slice())
        .execute(conn)
        .await
        .map_err(DbError::from)?;
    Ok(())
}

async fn valid_device(
    conn: &mut PgConnection,
    user: UserId,
    device_hash: Option<&[u8]>,
) -> Result<Option<[u8; 32]>, AppError> {
    let Some(hash) = device_hash else {
        return Ok(None);
    };
    let found: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT token_hash FROM trusted_devices \
         WHERE token_hash = $1 AND user_id = $2 AND expires_at > now()",
    )
    .bind(hash)
    .bind(user.as_uuid())
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    Ok(found.and_then(|hash| hash.try_into().ok()))
}

type ChallengeRow = (Uuid, Option<Vec<u8>>);

pub async fn complete_mfa(
    db: &Db,
    key: Option<&DataKey>,
    challenge: &Token,
    code: &str,
    ctx: &EventContext,
) -> Result<LoginResult, AppError> {
    let mut tx = db.system_tx().await?;
    let row: Option<ChallengeRow> = sqlx::query_as(
        "SELECT user_id, device_hash FROM mfa_challenges \
         WHERE token_hash = $1 AND expires_at > now()",
    )
    .bind(challenge.hash().as_slice())
    .fetch_optional(tx.conn())
    .await
    .map_err(DbError::from)?;
    let Some((user, device_hash)) = row else {
        return Err(AppError::Unauthorized);
    };
    let user = UserId::from_uuid(user);
    let counted: Option<i32> = sqlx::query_scalar(
        "UPDATE mfa_challenges SET attempts = attempts + 1 \
         WHERE token_hash = $1 AND attempts < $2 RETURNING attempts",
    )
    .bind(challenge.hash().as_slice())
    .bind(MAX_CHALLENGE_ATTEMPTS)
    .fetch_optional(tx.conn())
    .await
    .map_err(DbError::from)?;
    if counted.is_none() {
        delete_challenge(tx.conn(), challenge).await?;
        tx.commit().await?;
        return Err(AppError::Unauthorized);
    }
    let key = key.ok_or_else(unavailable)?;
    if reserve_in(tx.conn(), LoginPath::Mfa(user)).await?.is_none() {
        return Err(AppError::RateLimited);
    }
    let trusted = valid_device(tx.conn(), user, device_hash.as_deref()).await?;
    let context = EventContext {
        device: trusted.is_some(),
        ..ctx.clone()
    };
    let Some(factor) = check_factor(tx.conn(), key, user, code).await? else {
        record_code_failure(tx.conn(), user, &context).await?;
        tx.commit().await?;
        return Err(AppError::Unauthenticated {
            code: MFA_CODE_INVALID,
        });
    };
    if factor == Factor::Recovery {
        let kind = EventKind::RecoveryCodeUsed;
        record_event(tx.conn(), kind, Some(user), &context).await?;
    }
    delete_challenge(tx.conn(), challenge).await?;
    let (device, device_hash) = match trusted {
        Some(hash) => (None, hash),
        None => {
            let token = issue_device(tx.conn(), user).await?;
            let kind = EventKind::DeviceTrusted;
            record_event(tx.conn(), kind, Some(user), &context).await?;
            queue_login_alert(tx.conn(), key, user, &context).await?;
            let hash = token.hash();
            (Some(token), hash)
        }
    };
    let active_organization_id = oldest_organization(tx.conn(), user).await?;
    let active = active_organization_id;
    let session = insert_session(tx.conn(), user, active, &context, Some(device_hash)).await?;
    clear_success(tx.conn(), LoginPath::Mfa(user)).await?;
    for kind in [EventKind::MfaSucceeded, EventKind::LoginSucceeded] {
        record_event(tx.conn(), kind, Some(user), &context).await?;
    }
    tx.commit().await?;
    Ok(LoginResult {
        user_id: user,
        active_organization_id,
        session,
        device,
    })
}
