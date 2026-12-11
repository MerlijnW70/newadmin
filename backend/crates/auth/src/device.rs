use std::time::Duration;

use db::DbError;
use kernel::{AppError, UserId};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::token::Token;

pub const DEVICE_TTL: Duration = Duration::from_secs(365 * 24 * 60 * 60);
pub const MAX_DEVICES: i64 = 20;

pub async fn issue_device(conn: &mut PgConnection, user: UserId) -> Result<Token, AppError> {
    let token = Token::generate();
    let hash = token.hash();
    sqlx::query(
        "INSERT INTO trusted_devices (token_hash, user_id, expires_at) \
         VALUES ($1, $2, now() + make_interval(secs => $3))",
    )
    .bind(hash.as_slice())
    .bind(user.as_uuid())
    .bind(DEVICE_TTL.as_secs_f64())
    .execute(&mut *conn)
    .await
    .map_err(DbError::from)?;
    sqlx::query(
        "DELETE FROM trusted_devices WHERE user_id = $1 AND token_hash <> $2 \
         AND token_hash NOT IN ( \
             SELECT token_hash FROM trusted_devices WHERE user_id = $1 AND token_hash <> $2 \
             ORDER BY last_used_at DESC, created_at DESC, token_hash LIMIT $3)",
    )
    .bind(user.as_uuid())
    .bind(hash.as_slice())
    .bind(MAX_DEVICES - 1)
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(token)
}

pub async fn check_device(
    conn: &mut PgConnection,
    token: &Token,
    email: &str,
) -> Result<Option<UserId>, AppError> {
    let user: Option<Uuid> = sqlx::query_scalar(
        "UPDATE trusted_devices d SET last_used_at = now() FROM users u \
         WHERE d.token_hash = $1 AND d.expires_at > now() AND u.id = d.user_id \
           AND u.email = $2 AND u.disabled_at IS NULL \
         RETURNING d.user_id",
    )
    .bind(token.hash().as_slice())
    .bind(email.trim().to_lowercase())
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    Ok(user.map(UserId::from_uuid))
}

pub async fn owns_device(
    conn: &mut PgConnection,
    token: &Token,
    user: UserId,
) -> Result<bool, AppError> {
    let owned = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM trusted_devices \
         WHERE token_hash = $1 AND user_id = $2 AND expires_at > now())",
    )
    .bind(token.hash().as_slice())
    .bind(user.as_uuid())
    .fetch_one(conn)
    .await
    .map_err(DbError::from)?;
    Ok(owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_live_a_year_and_are_capped() {
        assert_eq!(DEVICE_TTL.as_secs(), 31_536_000);
        assert_eq!(MAX_DEVICES, 20);
    }
}
