#![cfg(test)]

use std::net::IpAddr;

use auth::codes::TOKEN_INVALID;
use auth::mfa::current_step;
use auth::testing::mark_verified;
use auth::totp::{base32_decode, format_code, totp};
use auth::{
    AdminReset, EventContext, LoginInput, LoginOutcome, MailSetup, PasswordPolicy, SignupInput,
    Token, account_not_found, confirm_reset, confirm_totp, issue_admin_reset, issue_device, login,
    request_reset, signup, start_totp,
};
use config::DataKey;
use db::{Db, TestDb};
use kernel::{AppError, UserId};

const ANN: &str = "ann@example.com";
const ORIGIN: &str = "https://app.example.com";

fn key() -> DataKey {
    DataKey::new(*b"test-key-test-key-test-key-test!")
}

fn setup(key: &DataKey) -> MailSetup<'_> {
    MailSetup {
        key,
        origin: ORIGIN,
    }
}

fn ctx() -> EventContext {
    let ip: IpAddr = "203.0.113.9".parse().unwrap();
    EventContext::new(ip, Some("Laptop/1.0"), false)
}

fn password() -> String {
    Token::generate().encode()
}

fn invalid() -> AppError {
    AppError::BadRequest {
        code: TOKEN_INVALID,
        message: "The link is invalid or has expired".into(),
    }
}

async fn person(db: &Db, email: &str, password: &str) -> UserId {
    let input = SignupInput {
        email: email.into(),
        password: password.into(),
        display_name: "Ann Fictional".into(),
        organization_name: "Fictional Works".into(),
    };
    let policy = PasswordPolicy::default();
    signup(db, &policy, None, input, &ctx())
        .await
        .unwrap()
        .signed_in()
        .unwrap()
        .user_id
}

async fn sign_in(db: &Db, password: &str) -> Result<LoginOutcome, AppError> {
    let input = LoginInput {
        email: ANN.into(),
        password: password.into(),
        ip: "198.51.100.9".parse().unwrap(),
        user_agent: None,
        device: None,
    };
    login(db, None, input).await
}

async fn issue(db: &Db, email: &str) -> AdminReset {
    issue_admin_reset(db, email, ORIGIN).await.unwrap()
}

fn token_of(reset: &AdminReset) -> String {
    let prefix = format!("{ORIGIN}/reset-password#token=");
    reset.link.strip_prefix(&prefix).unwrap().to_string()
}

async fn confirm(db: &Db, token: &str, new: &str) -> Result<(), AppError> {
    let key = key();
    let policy = PasswordPolicy::default();
    confirm_reset(db, &policy, Some(setup(&key)), token, new, &ctx()).await
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

async fn run(db: &Db, sql: &str) {
    sqlx::query(sql).execute(db.pool()).await.unwrap();
}

#[tokio::test]
async fn r3_a_token_is_stored_and_no_mail_is_queued() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    person(db, ANN, &password()).await;
    let reset = issue(db, ANN).await;
    assert!(Token::decode(&token_of(&reset)).is_some());
    assert_eq!(count(db, "SELECT count(*) FROM account_mails").await, 0);
    let sql = "SELECT count(*) FROM account_tokens WHERE purpose = 'password_reset' \
               AND used_at IS NULL AND email = 'ann@example.com' \
               AND expires_at - created_at BETWEEN interval '29 minutes' AND interval '31 minutes'";
    assert_eq!(count(db, sql).await, 1);
    assert_eq!(reset.expires_at.len(), 20);
    let sql = "SELECT to_char(expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') \
               FROM account_tokens";
    let stored: String = sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap();
    assert_eq!(reset.expires_at, stored);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_the_link_resets_the_password_and_ends_sessions_and_devices() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let old = password();
    let user = person(db, ANN, &old).await;
    sign_in(db, &old).await.unwrap().signed_in().unwrap();
    let mut tx = db.system_tx().await.unwrap();
    issue_device(tx.conn(), user).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(count(db, "SELECT count(*) FROM trusted_devices").await, 2);
    let reset = issue(db, ANN).await;
    let new = password();
    confirm(db, &token_of(&reset), &new).await.unwrap();
    assert_eq!(count(db, "SELECT count(*) FROM sessions").await, 0);
    assert_eq!(count(db, "SELECT count(*) FROM trusted_devices").await, 0);
    assert_eq!(sign_in(db, &old).await.err(), Some(AppError::Unauthorized));
    sign_in(db, &new).await.unwrap().signed_in().unwrap();
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_a_second_issue_invalidates_the_first_link() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    person(db, ANN, &password()).await;
    let first = issue(db, ANN).await;
    let second = issue(db, ANN).await;
    assert_ne!(first.link, second.link);
    let sql = "SELECT count(*) FROM account_tokens WHERE used_at IS NULL";
    assert_eq!(count(db, sql).await, 1);
    assert_eq!(
        confirm(db, &token_of(&first), &password()).await,
        Err(invalid())
    );
    confirm(db, &token_of(&second), &password()).await.unwrap();
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_the_event_is_recorded_as_the_server_cli() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let user = person(db, ANN, &password()).await;
    issue(db, ANN).await;
    let sql = "SELECT user_id FROM auth_events WHERE kind = 'password_reset_issued_by_admin' \
               AND ip IS NULL AND user_agent = 'server-cli' AND device = false";
    let owners: Vec<uuid::Uuid> = sqlx::query_scalar(sql).fetch_all(db.pool()).await.unwrap();
    assert_eq!(owners, [user.as_uuid()]);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_unknown_archived_and_inactive_accounts_are_not_found() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    person(db, ANN, &password()).await;
    for email in ["nobody@example.com", "not an email", ""] {
        let answer = issue_admin_reset(db, email, ORIGIN).await;
        assert_eq!(answer, Err(account_not_found()), "{email}");
    }
    run(db, "UPDATE users SET disabled_at = now()").await;
    let answer = issue_admin_reset(db, ANN, ORIGIN).await;
    assert_eq!(answer, Err(account_not_found()));
    assert_eq!(count(db, "SELECT count(*) FROM account_tokens").await, 0);
    let sql = "SELECT count(*) FROM auth_events WHERE kind = 'password_reset_issued_by_admin'";
    assert_eq!(count(db, sql).await, 0);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_the_reset_throttle_is_untouched() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    person(db, ANN, &password()).await;
    request_reset(db, Some(setup(&key)), ANN, &ctx())
        .await
        .unwrap();
    let sql = "SELECT count(*) FROM login_attempts";
    let before = count(db, sql).await;
    assert!(before > 0);
    for _ in 0..6 {
        issue(db, ANN).await;
    }
    assert_eq!(count(db, sql).await, before);
    let sql = "SELECT count(*) FROM account_tokens WHERE used_at IS NULL";
    assert_eq!(count(db, sql).await, 1);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e1_case_and_whitespace_resolve_to_the_same_account() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let user = person(db, ANN, &password()).await;
    issue(db, " ANN@Example.COM ").await;
    let sql = "SELECT user_id FROM account_tokens WHERE purpose = 'password_reset'";
    let owners: Vec<uuid::Uuid> = sqlx::query_scalar(sql).fetch_all(db.pool()).await.unwrap();
    assert_eq!(owners, [user.as_uuid()]);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_mfa_survives_an_admin_reset() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    let user = person(db, ANN, &password()).await;
    let started = start_totp(db, Some(&key), user, "Test App").await.unwrap();
    let secret: [u8; 20] = base32_decode(&started.secret_base32)
        .unwrap()
        .try_into()
        .unwrap();
    let code = format_code(totp(&secret, current_step()));
    confirm_totp(db, Some(&key), user, &code, &ctx())
        .await
        .unwrap();
    mark_verified(db, user).await.unwrap();
    let reset = issue(db, ANN).await;
    let new = password();
    confirm(db, &token_of(&reset), &new).await.unwrap();
    let outcome = sign_in(db, &new).await.unwrap();
    assert!(matches!(outcome, LoginOutcome::MfaRequired { .. }));
    test_db.drop_db().await.unwrap();
}
