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
pub const OAUTH_REGISTER_WINDOW: Duration = Duration::from_secs(60 * 60);
pub const MAX_OAUTH_REGISTER: i64 = 20;
pub const OAUTH_TOKEN_WINDOW: Duration = Duration::from_secs(60);
pub const MAX_OAUTH_TOKEN: i64 = 60;
pub const ACCOUNT_MAIL_WINDOW: Duration = Duration::from_secs(60 * 60);
pub const MAX_VERIFY_RESEND: i64 = 3;
pub const MAX_RESET_EMAIL: i64 = 5;
pub const MAX_RESET_IP: i64 = 20;
pub const SIGNUP_EXISTING_WINDOW: Duration = Duration::from_secs(24 * 60 * 60);
pub const MAX_SIGNUP_EXISTING: i64 = 3;
pub const SIGNUP_WINDOW: Duration = Duration::from_secs(60 * 60);
pub const MAX_SIGNUP: i64 = 10;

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
    OauthRegister,
    OauthToken,
    VerifyResend,
    ResetEmail,
    ResetIp,
    SignupExisting,
    Signup,
}

pub const SCOPES: [Scope; 15] = [
    Scope::EmailIp,
    Scope::Ip,
    Scope::Email,
    Scope::Device,
    Scope::PasswordChange,
    Scope::Mfa,
    Scope::Reauth,
    Scope::Passkey,
    Scope::OauthRegister,
    Scope::OauthToken,
    Scope::VerifyResend,
    Scope::ResetEmail,
    Scope::ResetIp,
    Scope::SignupExisting,
    Scope::Signup,
];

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
            Scope::OauthRegister => "oauth_register",
            Scope::OauthToken => "oauth_token",
            Scope::VerifyResend => "verify_resend",
            Scope::ResetEmail => "reset_email",
            Scope::ResetIp => "reset_ip",
            Scope::SignupExisting => "signup_existing",
            Scope::Signup => "signup",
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
            Scope::OauthRegister => MAX_OAUTH_REGISTER,
            Scope::OauthToken => MAX_OAUTH_TOKEN,
            Scope::VerifyResend => MAX_VERIFY_RESEND,
            Scope::ResetEmail => MAX_RESET_EMAIL,
            Scope::ResetIp => MAX_RESET_IP,
            Scope::SignupExisting => MAX_SIGNUP_EXISTING,
            Scope::Signup => MAX_SIGNUP,
        }
    }

    pub fn window(self) -> Duration {
        match self {
            Scope::OauthRegister => OAUTH_REGISTER_WINDOW,
            Scope::OauthToken => OAUTH_TOKEN_WINDOW,
            Scope::VerifyResend | Scope::ResetEmail | Scope::ResetIp => ACCOUNT_MAIL_WINDOW,
            Scope::SignupExisting => SIGNUP_EXISTING_WINDOW,
            Scope::Signup => SIGNUP_WINDOW,
            _ => LOGIN_WINDOW,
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
    OauthRegister(IpAddr),
    OauthToken(IpAddr),
    VerifyResend(UserId),
    Reset { email: &'a str, ip: IpAddr },
    SignupExisting(&'a str),
    Signup(IpAddr),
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

pub fn oauth_register_key(ip: IpAddr) -> [u8; 32] {
    Sha256::digest(format!("oauth_register:{ip}")).into()
}

pub fn oauth_token_key(ip: IpAddr) -> [u8; 32] {
    Sha256::digest(format!("oauth_token:{ip}")).into()
}

pub fn verify_resend_key(user: UserId) -> [u8; 32] {
    Sha256::digest(format!("verify_resend:{}", user.as_uuid())).into()
}

pub fn reset_email_key(email: &str) -> [u8; 32] {
    Sha256::digest(format!("reset_email:{}", normalized(email))).into()
}

pub fn reset_ip_key(ip: IpAddr) -> [u8; 32] {
    Sha256::digest(format!("reset_ip:{ip}")).into()
}

pub fn signup_existing_key(email: &str) -> [u8; 32] {
    Sha256::digest(format!("signup_existing:{}", normalized(email))).into()
}

pub fn signup_key(ip: IpAddr) -> [u8; 32] {
    Sha256::digest(format!("signup:{ip}")).into()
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
        LoginPath::Reset { email, ip } => vec![
            (Scope::ResetEmail, reset_email_key(email)),
            (Scope::ResetIp, reset_ip_key(ip)),
        ],
        LoginPath::OauthRegister(_)
        | LoginPath::OauthToken(_)
        | LoginPath::VerifyResend(_)
        | LoginPath::SignupExisting(_)
        | LoginPath::Signup(_) => vec![success_key(path)],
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
        LoginPath::OauthRegister(ip) => (Scope::OauthRegister, oauth_register_key(ip)),
        LoginPath::OauthToken(ip) => (Scope::OauthToken, oauth_token_key(ip)),
        LoginPath::VerifyResend(user) => (Scope::VerifyResend, verify_resend_key(user)),
        LoginPath::Reset { email, .. } => (Scope::ResetEmail, reset_email_key(email)),
        LoginPath::SignupExisting(email) => (Scope::SignupExisting, signup_existing_key(email)),
        LoginPath::Signup(ip) => (Scope::Signup, signup_key(ip)),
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
    .bind(scope.window().as_secs_f64())
    .fetch_one(conn)
    .await
    .map_err(DbError::from)?;
    Ok(count)
}

async fn is_blocked(conn: &mut PgConnection, path: LoginPath<'_>) -> Result<bool, AppError> {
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
    let names: Vec<&str> = SCOPES.iter().map(|scope| scope.as_str()).collect();
    let windows: Vec<f64> = SCOPES.iter().map(|s| s.window().as_secs_f64()).collect();
    sqlx::query(
        "DELETE FROM login_attempts a WHERE a.scope = 'legacy' \
         OR a.attempted_at <= now() - make_interval(secs => ( \
             SELECT w.secs FROM unnest($1::text[], $2::float8[]) AS w(scope, secs) \
             WHERE w.scope = a.scope))",
    )
    .bind(names)
    .bind(windows)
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

async fn record_failure_in(
    conn: &mut PgConnection,
    path: LoginPath<'_>,
) -> Result<Vec<i64>, AppError> {
    prune_in(conn).await?;
    let mut ids = Vec::new();
    for (scope, key) in keys(path) {
        let id = sqlx::query_scalar(
            "INSERT INTO login_attempts (scope, key_hash) VALUES ($1, $2) RETURNING id",
        )
        .bind(scope.as_str())
        .bind(key.as_slice())
        .fetch_one(&mut *conn)
        .await
        .map_err(DbError::from)?;
        ids.push(id);
    }
    Ok(ids)
}

pub async fn record_failure(db: &Db, path: LoginPath<'_>) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    record_failure_in(tx.conn(), path).await?;
    tx.commit().await?;
    Ok(())
}

pub fn lock_id(scope: Scope, key: &[u8; 32]) -> i64 {
    let digest: [u8; 32] = Sha256::new()
        .chain_update(scope.as_str())
        .chain_update(b"|")
        .chain_update(key)
        .finalize()
        .into();
    let [a, b, c, d, e, f, g, h, ..] = digest;
    i64::from_be_bytes([a, b, c, d, e, f, g, h])
}

pub fn lock_ids(path: LoginPath<'_>) -> Vec<i64> {
    let mut ids: Vec<i64> = keys(path)
        .iter()
        .map(|(scope, key)| lock_id(*scope, key))
        .collect();
    ids.sort_unstable();
    ids
}

async fn lock_in(conn: &mut PgConnection, path: LoginPath<'_>) -> Result<(), AppError> {
    for id in lock_ids(path) {
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(id)
            .execute(&mut *conn)
            .await
            .map_err(DbError::from)?;
    }
    Ok(())
}

pub(crate) async fn blocked_in(
    conn: &mut PgConnection,
    path: LoginPath<'_>,
) -> Result<bool, AppError> {
    lock_in(conn, path).await?;
    is_blocked(conn, path).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reservation(Vec<i64>);

impl Reservation {
    pub fn ids(&self) -> &[i64] {
        &self.0
    }
}

pub async fn reserve_in(
    conn: &mut PgConnection,
    path: LoginPath<'_>,
) -> Result<Option<Reservation>, AppError> {
    if blocked_in(conn, path).await? {
        return Ok(None);
    }
    let ids = record_failure_in(conn, path).await?;
    Ok(Some(Reservation(ids)))
}

pub async fn reserve(db: &Db, path: LoginPath<'_>) -> Result<Reservation, AppError> {
    let mut tx = db.system_tx().await?;
    let Some(reservation) = reserve_in(tx.conn(), path).await? else {
        tx.rollback().await?;
        return Err(AppError::RateLimited);
    };
    tx.commit().await?;
    Ok(reservation)
}

pub async fn take_slot(db: &Db, path: LoginPath<'_>) -> Result<(), AppError> {
    reserve(db, path).await.map(drop)
}

pub async fn release_in(
    conn: &mut PgConnection,
    reservation: &Reservation,
) -> Result<(), AppError> {
    sqlx::query("DELETE FROM login_attempts WHERE id = ANY($1)")
        .bind(reservation.ids())
        .execute(conn)
        .await
        .map_err(DbError::from)?;
    Ok(())
}

pub async fn release(db: &Db, reservation: &Reservation) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    release_in(tx.conn(), reservation).await?;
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
#[path = "throttle_tests.rs"]
mod tests;
