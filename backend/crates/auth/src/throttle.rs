use std::net::IpAddr;
use std::time::Duration;

use db::{Db, DbError};
use kernel::{AppError, UserId};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;

use crate::token::Token;

pub const LOGIN_WINDOW: Duration = Duration::from_secs(15 * 60);
pub const MAX_PER_EMAIL_IP: i64 = 5;
pub const MAX_PER_IP: i64 = 50;
pub const MAX_PER_EMAIL: i64 = 100;
pub const MAX_PER_DEVICE: i64 = 10;
pub const MAX_PASSWORD_CHANGE: i64 = 5;
pub const MAX_MFA: i64 = 5;
pub const MAX_REAUTH: i64 = 5;
pub const MAX_PASSKEY: i64 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    EmailIp,
    Ip,
    Email,
    Device,
    PasswordChange,
    Mfa,
    Reauth,
    Passkey,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::EmailIp => "email_ip",
            Scope::Ip => "ip",
            Scope::Email => "email",
            Scope::Device => "device",
            Scope::PasswordChange => "password_change",
            Scope::Mfa => "mfa",
            Scope::Reauth => "reauth",
            Scope::Passkey => "passkey",
        }
    }

    pub fn limit(self) -> i64 {
        match self {
            Scope::EmailIp => MAX_PER_EMAIL_IP,
            Scope::Ip => MAX_PER_IP,
            Scope::Email => MAX_PER_EMAIL,
            Scope::Device => MAX_PER_DEVICE,
            Scope::PasswordChange => MAX_PASSWORD_CHANGE,
            Scope::Mfa => MAX_MFA,
            Scope::Reauth => MAX_REAUTH,
            Scope::Passkey => MAX_PASSKEY,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum LoginPath<'a> {
    Device(&'a Token),
    Open { email: &'a str, ip: IpAddr },
    PasswordChange(UserId),
    Mfa(UserId),
    Reauth(UserId),
    Passkey(IpAddr),
}

fn normalized(email: &str) -> String {
    email.trim().to_lowercase()
}

pub fn email_key(email: &str) -> [u8; 32] {
    Sha256::digest(format!("email:{}", normalized(email))).into()
}

pub fn ip_key(ip: IpAddr) -> [u8; 32] {
    Sha256::digest(format!("ip:{ip}")).into()
}

pub fn email_ip_key(email: &str, ip: IpAddr) -> [u8; 32] {
    Sha256::digest(format!("email_ip:{}|{ip}", normalized(email))).into()
}

pub fn device_key(token: &Token) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"device:");
    hasher.update(token.hash());
    hasher.finalize().into()
}

pub fn password_change_key(user: UserId) -> [u8; 32] {
    Sha256::digest(format!("password_change:{}", user.as_uuid())).into()
}

pub fn mfa_key(user: UserId) -> [u8; 32] {
    Sha256::digest(format!("mfa:{}", user.as_uuid())).into()
}

pub fn reauth_key(user: UserId) -> [u8; 32] {
    Sha256::digest(format!("reauth:{}", user.as_uuid())).into()
}

pub fn passkey_key(ip: IpAddr) -> [u8; 32] {
    Sha256::digest(format!("passkey:{ip}")).into()
}

pub fn keys(path: LoginPath<'_>) -> Vec<(Scope, [u8; 32])> {
    match path {
        LoginPath::Device(token) => vec![(Scope::Device, device_key(token))],
        LoginPath::Open { email, ip } => vec![
            (Scope::EmailIp, email_ip_key(email, ip)),
            (Scope::Ip, ip_key(ip)),
            (Scope::Email, email_key(email)),
        ],
        LoginPath::PasswordChange(user) => {
            vec![(Scope::PasswordChange, password_change_key(user))]
        }
        LoginPath::Mfa(user) => vec![(Scope::Mfa, mfa_key(user))],
        LoginPath::Reauth(user) => vec![(Scope::Reauth, reauth_key(user))],
        LoginPath::Passkey(ip) => vec![(Scope::Passkey, passkey_key(ip))],
    }
}

pub fn success_key(path: LoginPath<'_>) -> (Scope, [u8; 32]) {
    match path {
        LoginPath::Device(token) => (Scope::Device, device_key(token)),
        LoginPath::Open { email, ip } => (Scope::EmailIp, email_ip_key(email, ip)),
        LoginPath::PasswordChange(user) => (Scope::PasswordChange, password_change_key(user)),
        LoginPath::Mfa(user) => (Scope::Mfa, mfa_key(user)),
        LoginPath::Reauth(user) => (Scope::Reauth, reauth_key(user)),
        LoginPath::Passkey(ip) => (Scope::Passkey, passkey_key(ip)),
    }
}

pub async fn attempts(
    conn: &mut PgConnection,
    scope: Scope,
    key: &[u8; 32],
) -> Result<i64, AppError> {
    let count = sqlx::query_scalar(
        "SELECT count(*) FROM login_attempts \
         WHERE scope = $1 AND key_hash = $2 \
           AND attempted_at > now() - make_interval(secs => $3)",
    )
    .bind(scope.as_str())
    .bind(key.as_slice())
    .bind(LOGIN_WINDOW.as_secs_f64())
    .fetch_one(conn)
    .await
    .map_err(DbError::from)?;
    Ok(count)
}

pub async fn is_blocked(conn: &mut PgConnection, path: LoginPath<'_>) -> Result<bool, AppError> {
    for (scope, key) in keys(path) {
        if attempts(conn, scope, &key).await? >= scope.limit() {
            return Ok(true);
        }
    }
    Ok(false)
}

pub async fn check_login_allowed(db: &Db, path: LoginPath<'_>) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    let blocked = is_blocked(tx.conn(), path).await?;
    tx.commit().await?;
    if blocked {
        return Err(AppError::RateLimited);
    }
    Ok(())
}

async fn prune_in(conn: &mut PgConnection) -> Result<(), AppError> {
    sqlx::query(
        "DELETE FROM login_attempts \
         WHERE scope = 'legacy' OR attempted_at <= now() - make_interval(secs => $1)",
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

pub async fn record_failure_in(
    conn: &mut PgConnection,
    path: LoginPath<'_>,
) -> Result<(), AppError> {
    prune_in(conn).await?;
    for (scope, key) in keys(path) {
        sqlx::query("INSERT INTO login_attempts (scope, key_hash) VALUES ($1, $2)")
            .bind(scope.as_str())
            .bind(key.as_slice())
            .execute(&mut *conn)
            .await
            .map_err(DbError::from)?;
    }
    Ok(())
}

pub async fn record_failure(db: &Db, path: LoginPath<'_>) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    record_failure_in(tx.conn(), path).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn clear_success(conn: &mut PgConnection, path: LoginPath<'_>) -> Result<(), AppError> {
    let (scope, key) = success_key(path);
    sqlx::query("DELETE FROM login_attempts WHERE scope = $1 AND key_hash = $2")
        .bind(scope.as_str())
        .bind(key.as_slice())
        .execute(conn)
        .await
        .map_err(DbError::from)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 0, 2, 1));

    #[test]
    fn limits_match_the_policy() {
        assert_eq!(LOGIN_WINDOW.as_secs(), 900);
        let limits = [
            (Scope::EmailIp, "email_ip", 5),
            (Scope::Ip, "ip", 50),
            (Scope::Email, "email", 100),
            (Scope::Device, "device", 10),
            (Scope::PasswordChange, "password_change", 5),
            (Scope::Mfa, "mfa", 5),
            (Scope::Reauth, "reauth", 5),
            (Scope::Passkey, "passkey", 20),
        ];
        for (scope, name, limit) in limits {
            assert_eq!((scope.as_str(), scope.limit()), (name, limit));
        }
    }

    #[test]
    fn keys_are_hashed_with_their_scope_prefix() {
        let expected: [u8; 32] = Sha256::digest(b"email:ann@example.com").into();
        assert_eq!(email_key("  Ann@Example.COM "), expected);
        let ip: [u8; 32] = Sha256::digest(b"ip:192.0.2.1").into();
        assert_eq!(ip_key(IP), ip);
        let pair: [u8; 32] = Sha256::digest(b"email_ip:ann@example.com|192.0.2.1").into();
        assert_eq!(email_ip_key(" ANN@example.com", IP), pair);
        let token = Token::generate();
        let mut device = b"device:".to_vec();
        device.extend_from_slice(&token.hash());
        let device: [u8; 32] = Sha256::digest(&device).into();
        assert_eq!(device_key(&token), device);
    }

    #[test]
    fn each_path_has_its_own_scopes() {
        let token = Token::generate();
        let device = LoginPath::Device(&token);
        assert_eq!(keys(device), vec![(Scope::Device, device_key(&token))]);
        assert_eq!(success_key(device), (Scope::Device, device_key(&token)));
        let open = LoginPath::Open {
            email: "ann@example.com",
            ip: IP,
        };
        let expected = vec![
            (Scope::EmailIp, email_ip_key("ann@example.com", IP)),
            (Scope::Ip, ip_key(IP)),
            (Scope::Email, email_key("ann@example.com")),
        ];
        assert_eq!(keys(open), expected);
        assert_eq!(success_key(open), expected[0]);
        let user = UserId::new();
        let text = format!("password_change:{}", user.as_uuid());
        let key: [u8; 32] = Sha256::digest(text.as_bytes()).into();
        assert_eq!(password_change_key(user), key);
        let change = LoginPath::PasswordChange(user);
        assert_eq!(keys(change), vec![(Scope::PasswordChange, key)]);
        assert_eq!(success_key(change), (Scope::PasswordChange, key));
        let text = format!("mfa:{}", user.as_uuid());
        let key: [u8; 32] = Sha256::digest(text.as_bytes()).into();
        assert_eq!(mfa_key(user), key);
        let mfa = LoginPath::Mfa(user);
        assert_eq!(keys(mfa), vec![(Scope::Mfa, key)]);
        assert_eq!(success_key(mfa), (Scope::Mfa, key));
        let text = format!("reauth:{}", user.as_uuid());
        let key: [u8; 32] = Sha256::digest(text.as_bytes()).into();
        assert_eq!(reauth_key(user), key);
        let reauth = LoginPath::Reauth(user);
        assert_eq!(keys(reauth), vec![(Scope::Reauth, key)]);
        assert_eq!(success_key(reauth), (Scope::Reauth, key));
        let key: [u8; 32] = Sha256::digest(b"passkey:192.0.2.1").into();
        assert_eq!(passkey_key(IP), key);
        let passkey = LoginPath::Passkey(IP);
        assert_eq!(keys(passkey), vec![(Scope::Passkey, key)]);
        assert_eq!(success_key(passkey), (Scope::Passkey, key));
    }
}
