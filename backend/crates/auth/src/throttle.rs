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
}

pub const SCOPES: [Scope; 14] = [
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
        }
    }

    pub fn window(self) -> Duration {
        match self {
            Scope::OauthRegister => OAUTH_REGISTER_WINDOW,
            Scope::OauthToken => OAUTH_TOKEN_WINDOW,
            Scope::VerifyResend | Scope::ResetEmail | Scope::ResetIp => ACCOUNT_MAIL_WINDOW,
            Scope::SignupExisting => SIGNUP_EXISTING_WINDOW,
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
        | LoginPath::SignupExisting(_) => vec![success_key(path)],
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

pub async fn take_slot(db: &Db, path: LoginPath<'_>) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    if is_blocked(tx.conn(), path).await? {
        tx.rollback().await?;
        return Err(AppError::RateLimited);
    }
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
            (Scope::OauthRegister, "oauth_register", 20),
            (Scope::OauthToken, "oauth_token", 60),
            (Scope::VerifyResend, "verify_resend", 3),
            (Scope::ResetEmail, "reset_email", 5),
            (Scope::ResetIp, "reset_ip", 20),
            (Scope::SignupExisting, "signup_existing", 3),
        ];
        for (scope, name, limit) in limits {
            assert_eq!((scope.as_str(), scope.limit()), (name, limit));
            let window = match name {
                "oauth_register" | "verify_resend" | "reset_email" | "reset_ip" => 3600,
                "oauth_token" => 60,
                "signup_existing" => 86_400,
                _ => 900,
            };
            assert_eq!(scope.window().as_secs(), window, "{name}");
        }
        let names: Vec<&str> = SCOPES.iter().map(|scope| scope.as_str()).collect();
        let listed: Vec<&str> = limits.iter().map(|(_, name, _)| *name).collect();
        assert_eq!(names, listed);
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
        let key: [u8; 32] = Sha256::digest(b"oauth_register:192.0.2.1").into();
        assert_eq!(oauth_register_key(IP), key);
        let register = LoginPath::OauthRegister(IP);
        assert_eq!(keys(register), vec![(Scope::OauthRegister, key)]);
        assert_eq!(success_key(register), (Scope::OauthRegister, key));
        let key: [u8; 32] = Sha256::digest(b"oauth_token:192.0.2.1").into();
        assert_eq!(oauth_token_key(IP), key);
        let token = LoginPath::OauthToken(IP);
        assert_eq!(keys(token), vec![(Scope::OauthToken, key)]);
        assert_eq!(success_key(token), (Scope::OauthToken, key));
        let text = format!("verify_resend:{}", user.as_uuid());
        let key: [u8; 32] = Sha256::digest(text.as_bytes()).into();
        assert_eq!(verify_resend_key(user), key);
        let resend = LoginPath::VerifyResend(user);
        assert_eq!(keys(resend), vec![(Scope::VerifyResend, key)]);
        assert_eq!(success_key(resend), (Scope::VerifyResend, key));
        let email: [u8; 32] = Sha256::digest(b"reset_email:ann@example.com").into();
        assert_eq!(reset_email_key(" Ann@Example.com"), email);
        let ip: [u8; 32] = Sha256::digest(b"reset_ip:192.0.2.1").into();
        assert_eq!(reset_ip_key(IP), ip);
        let reset = LoginPath::Reset {
            email: "ann@example.com",
            ip: IP,
        };
        let expected = vec![(Scope::ResetEmail, email), (Scope::ResetIp, ip)];
        assert_eq!(keys(reset), expected);
        assert_eq!(success_key(reset), expected[0]);
        let key: [u8; 32] = Sha256::digest(b"signup_existing:ann@example.com").into();
        assert_eq!(signup_existing_key(" Ann@Example.com"), key);
        let existing = LoginPath::SignupExisting("ann@example.com");
        assert_eq!(keys(existing), vec![(Scope::SignupExisting, key)]);
        assert_eq!(success_key(existing), (Scope::SignupExisting, key));
    }
}
