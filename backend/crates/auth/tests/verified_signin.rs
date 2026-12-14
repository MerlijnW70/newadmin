#![cfg(test)]

use std::net::IpAddr;

use auth::codes::EMAIL_NOT_VERIFIED;
use auth::mfa::current_step;
use auth::testing::{TEST_ORIGIN, TestPasskey};
use auth::throttle::MAX_VERIFY_RESEND;
use auth::totp::{base32_decode, format_code, totp};
use auth::{
    EventContext, LoginInput, LoginOutcome, LoginResult, MailSetup, NewPasskey, PasskeyContext,
    PasswordPolicy, SignupInput, Token, confirm_totp, deliver_due, finish_login,
    finish_registration, login, signup, start_login, start_registration, start_totp, verify_email,
};
use config::{DataKey, WebauthnSettings};
use db::{Db, TestDb};
use kernel::{AppError, UserId};
use mail_transport::{Mailbox, MemoryMailer};

const PASSWORD: &str = "correct horse battery";
const ANN: &str = "ann@example.com";
const BEN: &str = "ben@example.com";

fn key() -> DataKey {
    DataKey::new(*b"test-key-test-key-test-key-test!")
}

fn setup(key: &DataKey) -> MailSetup<'_> {
    MailSetup {
        key,
        origin: TEST_ORIGIN,
    }
}

fn ip() -> IpAddr {
    "198.51.100.80".parse().unwrap()
}

fn ctx() -> EventContext {
    EventContext::new(ip(), Some("Laptop/1.0"), false)
}

fn refused() -> AppError {
    AppError::Denied {
        code: EMAIL_NOT_VERIFIED,
    }
}

fn settings() -> Option<WebauthnSettings> {
    Some(WebauthnSettings::parse(TEST_ORIGIN, None, "Ledger Lane").unwrap())
}

async fn person(db: &Db, email: &str) -> UserId {
    let input = SignupInput {
        email: email.into(),
        password: PASSWORD.into(),
        display_name: "Ann Fictional".into(),
        organization_name: "Fictional Works".into(),
    };
    signup(db, &PasswordPolicy::default(), None, input, &ctx())
        .await
        .unwrap()
        .signed_in()
        .unwrap()
        .user_id
}

async fn enable_totp(db: &Db, user: UserId) {
    let started = start_totp(db, Some(&key()), user, "Test App")
        .await
        .unwrap();
    let secret: [u8; 20] = base32_decode(&started.secret_base32)
        .unwrap()
        .try_into()
        .unwrap();
    let code = format_code(totp(&secret, current_step()));
    confirm_totp(db, Some(&key()), user, &code, &ctx())
        .await
        .unwrap();
}

async fn sign_in(
    db: &Db,
    mail: Option<MailSetup<'_>>,
    email: &str,
    password: &str,
    device: Option<Token>,
) -> Result<LoginOutcome, AppError> {
    let input = LoginInput {
        email: email.into(),
        password: password.into(),
        ip: ip(),
        user_agent: Some("Laptop/1.0".into()),
        device,
    };
    login(db, mail, input).await
}

async fn enroll(db: &Db, passkey: &mut TestPasskey, user: UserId) {
    let (ceremony, options) = start_registration(db, settings().as_ref(), user)
        .await
        .unwrap();
    let credential = passkey.register(&options).unwrap();
    let new = NewPasskey {
        ceremony: &ceremony,
        credential: &credential,
        name: "Phone",
    };
    finish_registration(db, settings().as_ref(), user, new, &ctx())
        .await
        .unwrap();
}

async fn passkey_sign_in(
    db: &Db,
    mail: Option<MailSetup<'_>>,
    passkey: &mut TestPasskey,
) -> Result<LoginResult, AppError> {
    let (ceremony, options) = start_login(db, settings().as_ref(), ip()).await.unwrap();
    let credential = passkey.sign(&options).unwrap();
    let input = PasskeyContext {
        ip: ip(),
        user_agent: Some("Phone/9.0"),
        device: None,
    };
    finish_login(
        db,
        settings().as_ref(),
        mail,
        &ceremony,
        &credential,
        &input,
    )
    .await
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

async fn events(db: &Db, kind: &str) -> i64 {
    let sql = format!("SELECT count(*) FROM auth_events WHERE kind = '{kind}'");
    count(db, &sql).await
}

async fn verify_mails(db: &Db) -> i64 {
    count(
        db,
        "SELECT count(*) FROM account_mails WHERE kind = 'verify_email'",
    )
    .await
}

async fn login_failures(db: &Db) -> i64 {
    let sql = "SELECT count(*) FROM login_attempts WHERE scope IN ('email_ip', 'ip', 'email')";
    count(db, sql).await
}

async fn sessions(db: &Db) -> i64 {
    count(db, "SELECT count(*) FROM sessions").await
}

async fn verify_latest(db: &Db) {
    let mailer = MemoryMailer::new();
    let from = Mailbox::address("noreply@example.com");
    deliver_due(db, &key(), &mailer, &from).await.unwrap();
    let sent = mailer.sent();
    let body = &sent.last().unwrap().text_body;
    let marker = format!("{TEST_ORIGIN}/verify-email#token=");
    let start = body.find(&marker).unwrap() + marker.len();
    let token = body
        .get(start..)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap();
    verify_email(db, token, &ctx()).await.unwrap();
}

#[tokio::test]
async fn e1_the_right_password_of_an_unverified_account_is_refused() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    let user = person(db, ANN).await;
    enable_totp(db, user).await;
    let sessions_before = sessions(db).await;
    let wrong = sign_in(db, Some(setup(&key)), ANN, "wrong horse battery", None).await;
    assert_eq!(wrong.unwrap_err(), AppError::Unauthorized);
    let failures = login_failures(db).await;
    assert!(failures > 0);
    assert_eq!(events(db, "login_failed").await, 1);
    let right = sign_in(db, Some(setup(&key)), ANN, PASSWORD, None).await;
    assert_eq!(right.unwrap_err(), refused());
    assert_eq!(verify_mails(db).await, 1);
    let sql = "SELECT count(*) FROM account_tokens WHERE purpose = 'verify_email' \
               AND used_at IS NULL";
    assert_eq!(count(db, sql).await, 1);
    assert_eq!(events(db, "signin_unverified").await, 1);
    let sql = format!(
        "SELECT count(*) FROM auth_events WHERE kind = 'signin_unverified' \
         AND user_id = '{}' AND ip = '198.51.100.80' AND user_agent = 'Laptop/1.0'",
        user.as_uuid()
    );
    assert_eq!(count(db, &sql).await, 1);
    assert_eq!(sessions(db).await, sessions_before);
    assert_eq!(count(db, "SELECT count(*) FROM mfa_challenges").await, 0);
    assert_eq!(events(db, "mfa_challenge_issued").await, 0);
    let sql = "SELECT count(*) FROM account_mails WHERE kind = 'login_alert'";
    assert_eq!(count(db, sql).await, 0);
    assert_eq!(events(db, "login_succeeded").await, 0);
    assert_eq!(events(db, "device_trusted").await, 0);
    assert_eq!(login_failures(db).await, failures);
    assert_eq!(events(db, "login_failed").await, 1);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e1_a_trusted_device_does_not_skip_the_check() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    person(db, ANN).await;
    let LoginOutcome::SignedIn(first) = sign_in(db, None, ANN, PASSWORD, None).await.unwrap()
    else {
        panic!("a second factor was asked");
    };
    let sessions_before = sessions(db).await;
    let again = sign_in(db, Some(setup(&key)), ANN, PASSWORD, first.device).await;
    assert_eq!(again.unwrap_err(), refused());
    assert_eq!(sessions(db).await, sessions_before);
    assert_eq!(verify_mails(db).await, 1);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_refused_sign_ins_respect_the_resend_throttle() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    person(db, ANN).await;
    for _ in 0..10 {
        let outcome = sign_in(db, Some(setup(&key)), ANN, PASSWORD, None).await;
        assert_eq!(outcome.unwrap_err(), refused());
    }
    assert_eq!(MAX_VERIFY_RESEND, 3);
    assert_eq!(verify_mails(db).await, MAX_VERIFY_RESEND);
    assert_eq!(events(db, "signin_unverified").await, 10);
    assert_eq!(login_failures(db).await, 0);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e3_after_verifying_the_user_signs_in() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    person(db, ANN).await;
    let refused_first = sign_in(db, Some(setup(&key)), ANN, PASSWORD, None).await;
    assert_eq!(refused_first.unwrap_err(), refused());
    verify_latest(db).await;
    let outcome = sign_in(db, Some(setup(&key)), ANN, PASSWORD, None).await;
    assert!(matches!(outcome.unwrap(), LoginOutcome::SignedIn(_)));
    assert_eq!(verify_mails(db).await, 1);
    assert_eq!(events(db, "signin_unverified").await, 1);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e3_a_second_factor_is_asked_only_after_verifying() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    let user = person(db, BEN).await;
    enable_totp(db, user).await;
    let first = sign_in(db, Some(setup(&key)), BEN, PASSWORD, None).await;
    assert_eq!(first.unwrap_err(), refused());
    assert_eq!(count(db, "SELECT count(*) FROM mfa_challenges").await, 0);
    verify_latest(db).await;
    let outcome = sign_in(db, Some(setup(&key)), BEN, PASSWORD, None).await;
    assert!(matches!(
        outcome.unwrap(),
        LoginOutcome::MfaRequired { user: asked, .. } if asked == user
    ));
    assert_eq!(count(db, "SELECT count(*) FROM mfa_challenges").await, 1);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e4_without_mail_an_unverified_user_signs_in() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let user = person(db, ANN).await;
    let outcome = sign_in(db, None, ANN, PASSWORD, None).await.unwrap();
    assert!(matches!(outcome, LoginOutcome::SignedIn(ref result) if result.user_id == user));
    let mut passkey = TestPasskey::new().unwrap();
    enroll(db, &mut passkey, user).await;
    let result = passkey_sign_in(db, None, &mut passkey).await.unwrap();
    assert_eq!(result.user_id, user);
    assert_eq!(verify_mails(db).await, 0);
    assert_eq!(events(db, "signin_unverified").await, 0);
    let sql = "SELECT email_verified_at IS NULL FROM users";
    let unverified: bool = sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap();
    assert!(unverified);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r2_a_passkey_sign_in_needs_a_verified_email_with_mail() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    let user = person(db, ANN).await;
    let mut passkey = TestPasskey::new().unwrap();
    enroll(db, &mut passkey, user).await;
    let sessions_before = sessions(db).await;
    let first = passkey_sign_in(db, Some(setup(&key)), &mut passkey).await;
    assert_eq!(first.unwrap_err(), refused());
    assert_eq!(sessions(db).await, sessions_before);
    assert_eq!(verify_mails(db).await, 1);
    assert_eq!(events(db, "signin_unverified").await, 1);
    assert_eq!(events(db, "passkey_login_succeeded").await, 0);
    assert_eq!(events(db, "passkey_login_failed").await, 0);
    let sql = "SELECT count(*) FROM login_attempts WHERE scope = 'passkey'";
    assert_eq!(count(db, sql).await, 0);
    let sql = "SELECT count(*) FROM account_mails WHERE kind = 'login_alert'";
    assert_eq!(count(db, sql).await, 0);
    verify_latest(db).await;
    let result = passkey_sign_in(db, Some(setup(&key)), &mut passkey).await;
    assert_eq!(result.unwrap().user_id, user);
    assert_eq!(sessions(db).await, sessions_before + 1);
    test_db.drop_db().await.unwrap();
}
