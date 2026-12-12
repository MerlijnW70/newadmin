use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use db::{Db, DbError};
use kernel::{AppError, UserId};
use sqlx::PgConnection;

pub const EVENT_RETENTION: Duration = Duration::from_secs(180 * 24 * 60 * 60);
pub const PRUNE_INTERVAL: Duration = Duration::from_secs(60 * 60);
pub const MAX_USER_AGENT_CHARS: usize = 200;
pub const CLI_USER_AGENT: &str = "server-cli";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    LoginSucceeded,
    LoginFailed,
    LoginThrottled,
    Logout,
    DeviceTrusted,
    PasswordRehashed,
    PasswordChanged,
    PasswordChangeFailed,
    SessionRevoked,
    SessionsRevoked,
    DeviceRevoked,
    MfaChallengeIssued,
    MfaSucceeded,
    MfaFailed,
    MfaEnabled,
    MfaDisabled,
    RecoveryCodeUsed,
    RecoveryCodesRegenerated,
    Reauthenticated,
    ReauthFailed,
    PasskeyRegistered,
    PasskeyRenamed,
    PasskeyRemoved,
    PasskeyLoginSucceeded,
    PasskeyLoginFailed,
    PasswordBreachDetected,
    EmailVerified,
    PasswordReset,
    PasswordResetRequested,
    SignupRequested,
    PasswordResetIssuedByAdmin,
    SigninUnverified,
    AccountReclaimed,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::LoginSucceeded => "login_succeeded",
            EventKind::LoginFailed => "login_failed",
            EventKind::LoginThrottled => "login_throttled",
            EventKind::Logout => "logout",
            EventKind::DeviceTrusted => "device_trusted",
            EventKind::PasswordRehashed => "password_rehashed",
            EventKind::PasswordChanged => "password_changed",
            EventKind::PasswordChangeFailed => "password_change_failed",
            EventKind::SessionRevoked => "session_revoked",
            EventKind::SessionsRevoked => "sessions_revoked",
            EventKind::DeviceRevoked => "device_revoked",
            EventKind::MfaChallengeIssued => "mfa_challenge_issued",
            EventKind::MfaSucceeded => "mfa_succeeded",
            EventKind::MfaFailed => "mfa_failed",
            EventKind::MfaEnabled => "mfa_enabled",
            EventKind::MfaDisabled => "mfa_disabled",
            EventKind::RecoveryCodeUsed => "recovery_code_used",
            EventKind::RecoveryCodesRegenerated => "recovery_codes_regenerated",
            EventKind::Reauthenticated => "reauthenticated",
            EventKind::ReauthFailed => "reauth_failed",
            EventKind::PasskeyRegistered => "passkey_registered",
            EventKind::PasskeyRenamed => "passkey_renamed",
            EventKind::PasskeyRemoved => "passkey_removed",
            EventKind::PasskeyLoginSucceeded => "passkey_login_succeeded",
            EventKind::PasskeyLoginFailed => "passkey_login_failed",
            EventKind::PasswordBreachDetected => "password_breach_detected",
            EventKind::EmailVerified => "email_verified",
            EventKind::PasswordReset => "password_reset",
            EventKind::PasswordResetRequested => "password_reset_requested",
            EventKind::SignupRequested => "signup_requested",
            EventKind::PasswordResetIssuedByAdmin => "password_reset_issued_by_admin",
            EventKind::SigninUnverified => "signin_unverified",
            EventKind::AccountReclaimed => "account_reclaimed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventContext {
    pub ip: IpAddr,
    pub user_agent: Option<String>,
    pub device: bool,
}

impl EventContext {
    pub fn new(ip: IpAddr, user_agent: Option<&str>, device: bool) -> EventContext {
        EventContext {
            ip,
            user_agent: user_agent.map(cut_user_agent),
            device,
        }
    }
}

pub fn cut_user_agent(user_agent: &str) -> String {
    user_agent.chars().take(MAX_USER_AGENT_CHARS).collect()
}

pub async fn record_event(
    conn: &mut PgConnection,
    kind: EventKind,
    user: Option<UserId>,
    context: &EventContext,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO auth_events (user_id, kind, ip, user_agent, device) \
         VALUES ($1, $2, $3::inet, $4, $5)",
    )
    .bind(user.map(|user| user.as_uuid()))
    .bind(kind.as_str())
    .bind(context.ip.to_string())
    .bind(context.user_agent.as_deref())
    .bind(context.device)
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

pub async fn record_cli_event(
    conn: &mut PgConnection,
    kind: EventKind,
    user: UserId,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO auth_events (user_id, kind, ip, user_agent, device) \
         VALUES ($1, $2, NULL, $3, false)",
    )
    .bind(user.as_uuid())
    .bind(kind.as_str())
    .bind(CLI_USER_AGENT)
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

pub async fn record(
    db: &Db,
    kind: EventKind,
    user: Option<UserId>,
    context: &EventContext,
) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    record_event(tx.conn(), kind, user, context).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn prune(db: &Db) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    sqlx::query("DELETE FROM auth_events WHERE created_at <= now() - make_interval(secs => $1)")
        .bind(EVENT_RETENTION.as_secs_f64())
        .execute(tx.conn())
        .await
        .map_err(DbError::from)?;
    sqlx::query("DELETE FROM trusted_devices WHERE expires_at <= now()")
        .execute(tx.conn())
        .await
        .map_err(DbError::from)?;
    sqlx::query("DELETE FROM mfa_challenges WHERE expires_at <= now()")
        .execute(tx.conn())
        .await
        .map_err(DbError::from)?;
    sqlx::query("DELETE FROM webauthn_ceremonies WHERE expires_at <= now()")
        .execute(tx.conn())
        .await
        .map_err(DbError::from)?;
    sqlx::query("DELETE FROM idempotency_keys WHERE expires_at <= now()")
        .execute(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(())
}

#[derive(Debug, Default)]
pub struct PruneGate {
    last: AtomicU64,
}

impl PruneGate {
    pub const fn new() -> PruneGate {
        PruneGate {
            last: AtomicU64::new(0),
        }
    }

    pub fn claim(&self, now_secs: u64) -> bool {
        let last = self.last.load(Ordering::Acquire);
        if now_secs.saturating_sub(last) < PRUNE_INTERVAL.as_secs() {
            return false;
        }
        self.last
            .compare_exchange(last, now_secs, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}

static PRUNE_GATE: PruneGate = PruneGate::new();

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

pub async fn prune_if_due(db: &Db) -> Result<bool, AppError> {
    if !PRUNE_GATE.claim(now_secs()) {
        return Ok(false);
    }
    prune(db).await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_constants() {
        assert_eq!(EVENT_RETENTION.as_secs(), 15_552_000);
        assert_eq!(PRUNE_INTERVAL.as_secs(), 3600);
        assert_eq!(MAX_USER_AGENT_CHARS, 200);
        assert_eq!(CLI_USER_AGENT, "server-cli");
    }

    #[test]
    fn kinds_have_their_database_names() {
        let kinds = [
            (EventKind::LoginSucceeded, "login_succeeded"),
            (EventKind::LoginFailed, "login_failed"),
            (EventKind::LoginThrottled, "login_throttled"),
            (EventKind::Logout, "logout"),
            (EventKind::DeviceTrusted, "device_trusted"),
            (EventKind::PasswordRehashed, "password_rehashed"),
            (EventKind::PasswordChanged, "password_changed"),
            (EventKind::PasswordChangeFailed, "password_change_failed"),
            (EventKind::SessionRevoked, "session_revoked"),
            (EventKind::SessionsRevoked, "sessions_revoked"),
            (EventKind::DeviceRevoked, "device_revoked"),
            (EventKind::MfaChallengeIssued, "mfa_challenge_issued"),
            (EventKind::MfaSucceeded, "mfa_succeeded"),
            (EventKind::MfaFailed, "mfa_failed"),
            (EventKind::MfaEnabled, "mfa_enabled"),
            (EventKind::MfaDisabled, "mfa_disabled"),
            (EventKind::RecoveryCodeUsed, "recovery_code_used"),
            (
                EventKind::RecoveryCodesRegenerated,
                "recovery_codes_regenerated",
            ),
            (EventKind::Reauthenticated, "reauthenticated"),
            (EventKind::ReauthFailed, "reauth_failed"),
            (EventKind::PasskeyRegistered, "passkey_registered"),
            (EventKind::PasskeyRenamed, "passkey_renamed"),
            (EventKind::PasskeyRemoved, "passkey_removed"),
            (EventKind::PasskeyLoginSucceeded, "passkey_login_succeeded"),
            (EventKind::PasskeyLoginFailed, "passkey_login_failed"),
            (
                EventKind::PasswordBreachDetected,
                "password_breach_detected",
            ),
            (EventKind::EmailVerified, "email_verified"),
            (EventKind::PasswordReset, "password_reset"),
            (
                EventKind::PasswordResetRequested,
                "password_reset_requested",
            ),
            (EventKind::SignupRequested, "signup_requested"),
            (
                EventKind::PasswordResetIssuedByAdmin,
                "password_reset_issued_by_admin",
            ),
            (EventKind::SigninUnverified, "signin_unverified"),
            (EventKind::AccountReclaimed, "account_reclaimed"),
        ];
        for (kind, name) in kinds {
            assert_eq!(kind.as_str(), name);
        }
    }

    #[test]
    fn user_agents_are_cut_on_a_character_boundary() {
        assert_eq!(cut_user_agent(&"é".repeat(201)), "é".repeat(200));
        assert_eq!(cut_user_agent(&"a".repeat(200)), "a".repeat(200));
        assert_eq!(cut_user_agent("Mozilla"), "Mozilla");
        let ip = IpAddr::from([192, 0, 2, 1]);
        let context = EventContext::new(ip, Some(&"€".repeat(250)), true);
        let expected = EventContext {
            ip,
            user_agent: Some("€".repeat(200)),
            device: true,
        };
        assert_eq!(context, expected);
        assert_eq!(EventContext::new(ip, None, false).user_agent, None);
    }

    #[test]
    fn the_gate_opens_at_most_once_per_hour() {
        let gate = PruneGate::new();
        assert!(gate.claim(10_000));
        assert!(!gate.claim(10_000));
        assert!(!gate.claim(13_599));
        assert!(gate.claim(13_600));
        assert!(!gate.claim(13_601));
        assert!(!gate.claim(5));
        assert!(gate.claim(17_200));
    }

    #[test]
    fn the_clock_is_past_the_epoch() {
        assert!(now_secs() > 1_700_000_000);
    }

    #[tokio::test]
    async fn prune_deletes_expired_idempotency_keys() {
        let test_db = db::TestDb::create().await.unwrap();
        let db = test_db.db();
        let sql = "WITH org AS (INSERT INTO organizations (name, slug) \
                   VALUES ('Fictional Works', 'fictional') RETURNING id), \
                   member AS (INSERT INTO users (email, display_name) \
                   VALUES ('ann@example.com', 'Ann') RETURNING id) \
                   INSERT INTO idempotency_keys (tenant_id, user_id, key, fingerprint, status, \
                   locked_until, created_at, expires_at) \
                   SELECT org.id, member.id, k.key, sha256(k.key::bytea), 'completed', now(), \
                   now() - k.age, now() - k.age + interval '24 hours' FROM org, member, \
                   (VALUES ('old', interval '24 hours'), ('fresh', interval '23 hours')) \
                   AS k(key, age)";
        sqlx::query(sql).execute(db.pool()).await.unwrap();
        prune(db).await.unwrap();
        let sql = "SELECT key FROM idempotency_keys";
        let left: Vec<String> = sqlx::query_scalar(sql).fetch_all(db.pool()).await.unwrap();
        assert_eq!(left, ["fresh"]);
        test_db.drop_db().await.unwrap();
    }
}
