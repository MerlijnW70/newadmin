#![cfg(test)]

use std::net::IpAddr;

use auth::codes::{MFA_CODE_INVALID, MFA_REQUIRED};
use auth::mfa::current_step;
use auth::throttle::{email_ip_key, mfa_key};
use auth::totp::{base32_decode, format_code, totp};
use auth::{
    CHALLENGE_TTL, EventContext, LoginInput, LoginOutcome, LoginResult, MAX_CHALLENGE_ATTEMPTS,
    MfaStatus, PasswordPolicy, RecoveryCodes, SignupInput, Token, complete_mfa, confirm_totp,
    login, mfa_status, resolve_session, signup, start_totp,
};
use config::DataKey;
use db::{Db, TestDb};
use kernel::{AppError, UserId};

const PASSWORD: &str = "correct horse battery";
const ANN: &str = "ann@example.com";

fn key() -> DataKey {
    DataKey::new(*b"test-key-test-key-test-key-test!")
}

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn ctx() -> EventContext {
    EventContext::new(ip("203.0.113.40"), Some("Phone/7.0"), false)
}

fn invalid() -> AppError {
    AppError::Unauthenticated {
        code: MFA_CODE_INVALID,
    }
}

async fn person(db: &Db, email: &str) -> UserId {
    let input = SignupInput {
        email: email.into(),
        password: PASSWORD.into(),
        display_name: "Sam Fictional".into(),
        organization_name: "Fictional Works".into(),
    };
    signup(
        db,
        &PasswordPolicy::default(),
        None,
        input,
        &EventContext::new(ip("192.0.2.50"), None, false),
    )
    .await
    .unwrap()
    .signed_in()
    .unwrap()
    .user_id
}

async fn enable(db: &Db, user: UserId) -> ([u8; 20], RecoveryCodes) {
    let setup = start_totp(db, Some(&key()), user, "Test App")
        .await
        .unwrap();
    let secret: [u8; 20] = base32_decode(&setup.secret_base32)
        .unwrap()
        .try_into()
        .unwrap();
    let code = format_code(totp(&secret, current_step()));
    let ctx = ctx();
    let codes = confirm_totp(db, Some(&key()), user, &code, &ctx).await;
    sqlx::query("UPDATE user_totp SET last_step = NULL")
        .execute(db.pool())
        .await
        .unwrap();
    (secret, codes.unwrap())
}

async fn sign_in(db: &Db, password: &str, device: Option<Token>) -> Result<LoginOutcome, AppError> {
    let input = LoginInput {
        email: ANN.into(),
        password: password.into(),
        ip: ip("198.51.100.40"),
        user_agent: Some("Laptop/1.0".into()),
        device,
    };
    login(db, None, input).await
}

async fn challenge(db: &Db, device: Option<Token>) -> Token {
    match sign_in(db, PASSWORD, device).await.unwrap() {
        LoginOutcome::MfaRequired { challenge, .. } => challenge,
        LoginOutcome::SignedIn(_) => unreachable!("signed in without a second factor"),
    }
}

async fn complete(db: &Db, token: &Token, code: &str) -> Result<LoginResult, AppError> {
    complete_mfa(db, Some(&key()), token, code, &ctx()).await
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

async fn kinds(db: &Db) -> String {
    let sql = "SELECT string_agg(kind || ':' || device, ' ' ORDER BY id) FROM auth_events \
               WHERE kind NOT IN ('mfa_enabled', 'login_failed')";
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

async fn mfa_failures(db: &Db, user: UserId) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM login_attempts WHERE scope = 'mfa' AND key_hash = $1")
        .bind(mfa_key(user).as_slice())
        .fetch_one(db.pool())
        .await
        .unwrap()
}

fn status(left: i64) -> MfaStatus {
    MfaStatus {
        enabled: true,
        pending: false,
        recovery_codes_left: left,
    }
}

#[test]
fn r6_challenges_live_five_minutes_and_allow_five_attempts() {
    assert_eq!(CHALLENGE_TTL.as_secs(), 300);
    assert_eq!(MAX_CHALLENGE_ATTEMPTS, 5);
}

#[tokio::test]
async fn e1_the_password_alone_is_not_enough() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, ANN).await;
    start_totp(db, Some(&key()), ann, "Test App").await.unwrap();
    let LoginOutcome::SignedIn(pending) = sign_in(db, PASSWORD, None).await.unwrap() else {
        unreachable!("a pending setup asked for a second factor");
    };
    let (secret, _) = enable(db, ann).await;
    sqlx::query("DELETE FROM auth_events")
        .execute(db.pool())
        .await
        .unwrap();
    assert!(sign_in(db, "wrong password!", None).await.is_err());
    let sessions = count(db, "SELECT count(*) FROM sessions").await;
    let devices = count(db, "SELECT count(*) FROM trusted_devices").await;
    let token = challenge(db, None).await;
    assert_eq!(count(db, "SELECT count(*) FROM sessions").await, sessions);
    assert_eq!(
        count(db, "SELECT count(*) FROM trusted_devices").await,
        devices
    );
    let email_ip = email_ip_key(ANN, ip("198.51.100.40"));
    let sql = "SELECT count(*) FROM login_attempts WHERE key_hash = $1";
    let left: i64 = sqlx::query_scalar(sql)
        .bind(email_ip.as_slice())
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(left, 0);
    let row = "SELECT count(*) FROM mfa_challenges WHERE user_agent = 'Laptop/1.0' \
               AND host(ip) = '198.51.100.40' AND device_hash IS NULL AND attempts = 0 \
               AND expires_at BETWEEN now() + interval '299 seconds' AND now() + interval '301 seconds'";
    assert_eq!(count(db, row).await, 1);
    let code = format_code(totp(&secret, current_step()));
    let result = complete(db, &token, &code).await.unwrap();
    assert_eq!(result.user_id, ann);
    assert_eq!(
        result.active_organization_id,
        pending.active_organization_id
    );
    let device = result.device.unwrap();
    let info = resolve_session(db, &result.session.token)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(info.user_id, ann);
    let sql = format!(
        "SELECT count(*) FROM sessions WHERE device_hash = '\\x{}' AND host(ip) = '203.0.113.40' \
         AND user_agent = 'Phone/7.0'",
        hex(&device.hash())
    );
    assert_eq!(count(db, &sql).await, 1);
    assert_eq!(count(db, "SELECT count(*) FROM mfa_challenges").await, 0);
    assert_eq!(
        kinds(db).await,
        "mfa_challenge_issued:false device_trusted:false mfa_succeeded:false \
         login_succeeded:false"
    );
    let reused = complete(db, &token, &format_code(totp(&secret, current_step() + 1))).await;
    assert_eq!(reused.unwrap_err(), AppError::Unauthorized);
    let outcome = sign_in(db, PASSWORD, None).await.unwrap();
    let required = AppError::Unauthenticated { code: MFA_REQUIRED };
    assert_eq!(outcome.signed_in().unwrap_err(), required);
    test.drop_db().await.unwrap();
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[tokio::test]
async fn r6_a_trusted_device_is_kept_and_unknown_or_expired_challenges_fail() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, ANN).await;
    let LoginOutcome::SignedIn(first) = sign_in(db, PASSWORD, None).await.unwrap() else {
        unreachable!("signed in without a second factor");
    };
    let device = first.device.unwrap();
    let (secret, _) = enable(db, ann).await;
    sqlx::query("DELETE FROM auth_events")
        .execute(db.pool())
        .await
        .unwrap();
    let token = challenge(db, Some(device.clone())).await;
    let sql = format!(
        "SELECT count(*) FROM mfa_challenges WHERE device_hash = '\\x{}'",
        hex(&device.hash())
    );
    assert_eq!(count(db, &sql).await, 1);
    let unknown = complete(db, &Token::generate(), "000000").await;
    assert_eq!(unknown.unwrap_err(), AppError::Unauthorized);
    let result = complete(db, &token, &format_code(totp(&secret, current_step())))
        .await
        .unwrap();
    assert!(result.device.is_none());
    let sql = format!(
        "SELECT count(*) FROM sessions WHERE device_hash = '\\x{}'",
        hex(&device.hash())
    );
    assert_eq!(count(db, &sql).await, 2);
    assert_eq!(count(db, "SELECT count(*) FROM trusted_devices").await, 1);
    assert_eq!(
        kinds(db).await,
        "mfa_challenge_issued:true mfa_succeeded:true login_succeeded:true"
    );
    let expired = challenge(db, None).await;
    sqlx::query("UPDATE mfa_challenges SET expires_at = now() - interval '1 second'")
        .execute(db.pool())
        .await
        .unwrap();
    let code = format_code(totp(&secret, current_step() + 1));
    assert_eq!(
        complete(db, &expired, &code).await.unwrap_err(),
        AppError::Unauthorized
    );
    auth::events::prune(db).await.unwrap();
    assert_eq!(count(db, "SELECT count(*) FROM mfa_challenges").await, 0);
    sqlx::query("DELETE FROM trusted_devices")
        .execute(db.pool())
        .await
        .unwrap();
    let revoked = challenge(db, Some(device)).await;
    sqlx::query("UPDATE user_totp SET last_step = NULL")
        .execute(db.pool())
        .await
        .unwrap();
    let result = complete(db, &revoked, &code).await.unwrap();
    assert!(result.device.is_some());
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_a_used_totp_code_is_refused_at_the_same_step() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, ANN).await;
    let (secret, _) = enable(db, ann).await;
    let code = format_code(totp(&secret, current_step()));
    let first = challenge(db, None).await;
    complete(db, &first, &code).await.unwrap();
    let second = challenge(db, None).await;
    assert_eq!(complete(db, &second, &code).await.unwrap_err(), invalid());
    let sql = "SELECT count(*) FROM mfa_challenges WHERE attempts = 1";
    assert_eq!(count(db, sql).await, 1);
    assert_eq!(mfa_failures(db, ann).await, 1);
    let sql = "SELECT count(*) FROM auth_events WHERE kind = 'mfa_failed'";
    assert_eq!(count(db, sql).await, 1);
    let next = format_code(totp(&secret, current_step() + 1));
    complete(db, &second, &next).await.unwrap();
    assert_eq!(mfa_failures(db, ann).await, 0);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e4_a_recovery_code_completes_a_login_once() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, ANN).await;
    let (_, codes) = enable(db, ann).await;
    assert_eq!(mfa_status(db, ann).await.unwrap(), status(10));
    sqlx::query("DELETE FROM auth_events")
        .execute(db.pool())
        .await
        .unwrap();
    let first = challenge(db, None).await;
    let typed = format!(" {} ", codes.codes[3].replace('-', " ").to_lowercase());
    let result = complete(db, &first, &typed).await.unwrap();
    assert_eq!(result.user_id, ann);
    assert_eq!(mfa_status(db, ann).await.unwrap(), status(9));
    assert_eq!(
        kinds(db).await,
        "mfa_challenge_issued:false recovery_code_used:false device_trusted:false \
         mfa_succeeded:false login_succeeded:false"
    );
    let second = challenge(db, None).await;
    let again = complete(db, &second, &codes.codes[3]).await;
    assert_eq!(again.unwrap_err(), invalid());
    assert_eq!(mfa_status(db, ann).await.unwrap(), status(9));
    complete(db, &second, &codes.codes[4]).await.unwrap();
    assert_eq!(mfa_status(db, ann).await.unwrap(), status(8));
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e5_five_wrong_codes_delete_the_challenge() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, ANN).await;
    let (secret, _) = enable(db, ann).await;
    let token = challenge(db, None).await;
    let right = format_code(totp(&secret, current_step()));
    let wrong = format_code((totp(&secret, current_step()) + 500_000) % 1_000_000);
    for attempt in 1..=5 {
        assert_eq!(complete(db, &token, &wrong).await.unwrap_err(), invalid());
        let sql = format!("SELECT count(*) FROM mfa_challenges WHERE attempts = {attempt}");
        assert_eq!(count(db, &sql).await, 1);
    }
    assert_eq!(
        complete(db, &token, &right).await.unwrap_err(),
        AppError::Unauthorized
    );
    assert_eq!(count(db, "SELECT count(*) FROM mfa_challenges").await, 0);
    assert_eq!(
        count(
            db,
            "SELECT count(*) FROM sessions WHERE user_id IS NOT NULL"
        )
        .await,
        1
    );
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e5_wrong_codes_over_fresh_challenges_hit_the_user_scope() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, ANN).await;
    let (secret, _) = enable(db, ann).await;
    let wrong = format_code((totp(&secret, current_step()) + 500_000) % 1_000_000);
    for _ in 0..5 {
        let token = challenge(db, None).await;
        assert_eq!(complete(db, &token, &wrong).await.unwrap_err(), invalid());
    }
    assert_eq!(mfa_failures(db, ann).await, 5);
    let token = challenge(db, None).await;
    let right = format_code(totp(&secret, current_step()));
    let blocked = complete(db, &token, &right).await;
    assert_eq!(blocked.unwrap_err(), AppError::RateLimited);
    let sql = "SELECT count(*) FROM mfa_challenges WHERE attempts = 0";
    assert_eq!(count(db, sql).await, 1);
    sqlx::query("DELETE FROM login_attempts WHERE scope = 'mfa'")
        .execute(db.pool())
        .await
        .unwrap();
    complete(db, &token, &right).await.unwrap();
    test.drop_db().await.unwrap();
}

async fn wide(db: &Db, size: u32) -> Db {
    let sql = "SELECT current_database()::text";
    let name: String = sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap();
    let url = db::testing::with_database(&db::testing::admin_url(), &name);
    Db::connect(&url, size).await.unwrap()
}

#[tokio::test]
async fn e3_ten_concurrent_wrong_codes_on_one_challenge_evaluate_at_most_five() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, ANN).await;
    let (secret, _) = enable(db, ann).await;
    let wrong = format_code((totp(&secret, current_step()) + 500_000) % 1_000_000);
    let token = challenge(db, None).await;
    let pool = wide(db, 14).await;
    let mut holder = pool.system_tx().await.unwrap();
    sqlx::query("SELECT 1 FROM mfa_challenges WHERE token_hash = $1 FOR UPDATE")
        .bind(token.hash().as_slice())
        .execute(holder.conn())
        .await
        .unwrap();
    let attempts: Vec<_> = (0..10)
        .map(|_| {
            let (pool, token, wrong) = (pool.clone(), token.clone(), wrong.clone());
            tokio::spawn(async move { complete(&pool, &token, &wrong).await.map(drop) })
        })
        .collect();
    let waiting = "SELECT count(*) FROM pg_stat_activity \
                   WHERE datname = current_database() AND wait_event_type = 'Lock'";
    while count(db, waiting).await < 10 {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    holder.commit().await.unwrap();
    let mut outcomes = Vec::new();
    for attempt in attempts {
        outcomes.push(attempt.await.unwrap().unwrap_err());
    }
    let evaluated = outcomes.iter().filter(|error| **error == invalid()).count();
    let limited = outcomes
        .iter()
        .filter(|error| **error == AppError::Unauthorized)
        .count();
    assert_eq!((evaluated, limited), (5, 5));
    let failed = "SELECT count(*) FROM auth_events WHERE kind = 'mfa_failed'";
    assert_eq!(count(db, failed).await, 5);
    assert_eq!(mfa_failures(db, ann).await, 5);
    assert_eq!(count(db, "SELECT count(*) FROM mfa_challenges").await, 0);
    pool.pool().close().await;
    test.drop_db().await.unwrap();
}
