use std::time::Duration;

use db::{Db, DbError};
use kernel::AppError;
use sha2::{Digest, Sha256};
use sqlx::PgConnection;

pub const LOGIN_WINDOW: Duration = Duration::from_secs(15 * 60);
pub const MAX_PER_EMAIL: i64 = 5;
pub const MAX_PER_IP: i64 = 50;

pub fn email_key(email: &str) -> [u8; 32] {
    Sha256::digest(format!("email:{}", email.trim().to_lowercase())).into()
}

pub fn ip_key(ip: &str) -> [u8; 32] {
    Sha256::digest(format!("ip:{ip}")).into()
}

pub async fn check_login_allowed(db: &Db, email: &str, ip: &str) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    let (by_email, by_ip): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE key_hash = $1), count(*) FILTER (WHERE key_hash = $2) \
         FROM login_attempts \
         WHERE key_hash IN ($1, $2) AND attempted_at > now() - make_interval(secs => $3)",
    )
    .bind(email_key(email).as_slice())
    .bind(ip_key(ip).as_slice())
    .bind(LOGIN_WINDOW.as_secs_f64())
    .fetch_one(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    if by_email >= MAX_PER_EMAIL || by_ip >= MAX_PER_IP {
        return Err(AppError::RateLimited);
    }
    Ok(())
}

async fn prune_in(conn: &mut PgConnection) -> Result<(), AppError> {
    sqlx::query(
        "DELETE FROM login_attempts WHERE attempted_at <= now() - make_interval(secs => $1)",
    )
    .bind(LOGIN_WINDOW.as_secs_f64())
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

pub async fn prune(db: &Db) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    prune_in(tx.conn()).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn record_failure(db: &Db, email: &str, ip: &str) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    prune_in(tx.conn()).await?;
    sqlx::query("INSERT INTO login_attempts (key_hash) VALUES ($1), ($2)")
        .bind(email_key(email).as_slice())
        .bind(ip_key(ip).as_slice())
        .execute(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(())
}

pub async fn clear_email(db: &Db, email: &str) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    sqlx::query("DELETE FROM login_attempts WHERE key_hash = $1")
        .bind(email_key(email).as_slice())
        .execute(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_match_the_policy() {
        assert_eq!(LOGIN_WINDOW.as_secs(), 900);
        assert_eq!(MAX_PER_EMAIL, 5);
        assert_eq!(MAX_PER_IP, 50);
    }

    #[test]
    fn keys_are_hashed_with_their_prefix() {
        let expected: [u8; 32] = Sha256::digest(b"email:ann@example.com").into();
        assert_eq!(email_key("  Ann@Example.COM "), expected);
        assert_eq!(email_key("ann@example.com"), expected);
        let ip: [u8; 32] = Sha256::digest(b"ip:10.0.0.1").into();
        assert_eq!(ip_key("10.0.0.1"), ip);
        assert_ne!(email_key("10.0.0.1"), ip_key("10.0.0.1"));
    }
}
