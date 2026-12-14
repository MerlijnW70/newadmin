#![cfg(test)]

use std::net::IpAddr;
use std::sync::Arc;

use auth::codes::TOKEN_INVALID;
use auth::mfa::current_step;
use auth::testing::mark_verified;
use auth::totp::{base32_decode, format_code, totp};
use auth::{
    BreachList, EventContext, LoginInput, LoginOutcome, MailSetup, PasswordPolicy, SignupInput,
    Token, confirm_reset, confirm_totp, deliver_due, email_verified, login, request_reset, signup,
    start_totp,
};
use config::DataKey;
use db::{Db, TestDb};
use kernel::{AppError, FieldError, UserId};
use mail_transport::{Mailbox, MemoryMailer, OutgoingMail};
use sha1::{Digest, Sha1};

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

fn from(ip: &str) -> EventContext {
    let ip: IpAddr = ip.parse().unwrap();
    EventContext::new(ip, Some("Laptop/1.0"), false)
}

fn ctx() -> EventContext {
    from("203.0.113.9")
}

fn invalid() -> AppError {
    AppError::BadRequest {
        code: TOKEN_INVALID,
        message: "The link is invalid or has expired".into(),
    }
}

fn password() -> String {
    Token::generate().encode()
}

async fn person(db: &Db, password: &str) -> UserId {
    let input = SignupInput {
        email: ANN.into(),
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

async fn deliver(db: &Db, mailer: &MemoryMailer) -> Vec<OutgoingMail> {
    let from = Mailbox::address("noreply@example.com");
    let before = mailer.sent().len();
    deliver_due(db, &key(), mailer, &from).await.unwrap();
    mailer.sent().split_off(before)
}

fn token_in(mail: &OutgoingMail, path: &str) -> String {
    let marker = format!("{ORIGIN}/{path}#token=");
    let start = mail.text_body.find(&marker).unwrap() + marker.len();
    let rest = mail.text_body.get(start..).unwrap();
    rest.split_whitespace().next().unwrap().to_string()
}

async fn reset_token(db: &Db, mailer: &MemoryMailer) -> String {
    let key = key();
    request_reset(db, Some(setup(&key)), ANN, &ctx())
        .await
        .unwrap();
    let sent = deliver(db, mailer).await;
    assert_eq!(sent.len(), 1);
    token_in(&sent[0], "reset-password")
}

async fn confirm(db: &Db, token: &str, new: &str) -> Result<(), AppError> {
    let key = key();
    let policy = PasswordPolicy::default();
    confirm_reset(db, &policy, Some(setup(&key)), token, new, &ctx()).await
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

fn field(error: Result<(), AppError>) -> Vec<&'static str> {
    match error {
        Err(AppError::Validation { fields }) => fields
            .iter()
            .map(|f: &FieldError| f.code.as_str())
            .collect(),
        other => panic!("expected Err(AppError::Validation), got {other:?}"),
    }
}

#[tokio::test]
async fn r4_known_and_unknown_emails_answer_alike() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    person(db, &password()).await;
    for email in ["nobody@example.com", "not an email", " ANN@example.com "] {
        let answer = request_reset(db, Some(setup(&key)), email, &ctx()).await;
        assert_eq!(answer, Ok(()), "{email}");
    }
    let sql = "SELECT count(*) FROM account_mails WHERE kind = 'password_reset' \
               AND to_address = 'ann@example.com' AND subject = 'Wachtwoord opnieuw instellen'";
    assert_eq!(count(db, sql).await, 1);
    assert_eq!(count(db, "SELECT count(*) FROM account_mails").await, 1);
    let sql = "SELECT count(*) FROM account_tokens WHERE purpose = 'password_reset' \
               AND email = 'ann@example.com' AND expires_at - created_at \
               BETWEEN interval '29 minutes' AND interval '31 minutes'";
    assert_eq!(count(db, sql).await, 1);
    let sql = "SELECT count(*) FROM auth_events WHERE kind = 'password_reset_requested' \
               AND user_id IS NOT NULL";
    assert_eq!(count(db, sql).await, 1);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5b_without_a_setup_reset_queues_nothing_and_confirm_is_unavailable() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    person(db, &password()).await;
    assert_eq!(request_reset(db, None, ANN, &ctx()).await, Ok(()));
    assert_eq!(count(db, "SELECT count(*) FROM account_mails").await, 0);
    let policy = PasswordPolicy::default();
    let token = Token::generate().encode();
    let answer = confirm_reset(db, &policy, None, &token, &password(), &ctx()).await;
    assert_eq!(answer, Err(AppError::Unavailable));
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_throttled_requests_still_answer_and_queue_nothing() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    person(db, &password()).await;
    for _ in 0..5 {
        request_reset(db, Some(setup(&key)), ANN, &ctx())
            .await
            .unwrap();
    }
    let sql = "SELECT count(*) FROM account_mails";
    assert_eq!(count(db, sql).await, 5);
    let sql = "SELECT count(*) FROM account_tokens WHERE used_at IS NULL";
    assert_eq!(count(db, sql).await, 1);
    let other = from("192.0.2.200");
    assert_eq!(
        request_reset(db, Some(setup(&key)), ANN, &other).await,
        Ok(())
    );
    assert_eq!(count(db, "SELECT count(*) FROM account_mails").await, 5);
    let crowded = from("192.0.2.77");
    for n in 0..20 {
        let email = format!("nobody{n}@example.com");
        request_reset(db, Some(setup(&key)), &email, &crowded)
            .await
            .unwrap();
    }
    let sql = "DELETE FROM login_attempts WHERE scope = 'reset_email'";
    sqlx::query(sql).execute(db.pool()).await.unwrap();
    assert_eq!(
        request_reset(db, Some(setup(&key)), ANN, &crowded).await,
        Ok(())
    );
    assert_eq!(count(db, "SELECT count(*) FROM account_mails").await, 5);
    request_reset(db, Some(setup(&key)), ANN, &other)
        .await
        .unwrap();
    assert_eq!(count(db, "SELECT count(*) FROM account_mails").await, 6);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_confirm_sets_the_password_and_ends_every_session_and_device() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let old = password();
    let user = person(db, &old).await;
    for _ in 0..2 {
        sign_in(db, &old).await.unwrap().signed_in().unwrap();
    }
    sqlx::query("UPDATE users SET password_compromised_at = now()")
        .execute(db.pool())
        .await
        .unwrap();
    let mailer = MemoryMailer::new();
    let token = reset_token(db, &mailer).await;
    let new = password();
    confirm(db, &token, &new).await.unwrap();
    assert_eq!(count(db, "SELECT count(*) FROM sessions").await, 0);
    assert_eq!(count(db, "SELECT count(*) FROM trusted_devices").await, 0);
    let sql = "SELECT count(*) FROM users WHERE password_compromised_at IS NULL";
    assert_eq!(count(db, sql).await, 1);
    assert!(email_verified(db, user).await.unwrap());
    let sql = "SELECT count(*) FROM auth_events WHERE kind = 'password_reset'";
    assert_eq!(count(db, sql).await, 1);
    let notice = deliver(db, &mailer).await;
    assert_eq!(notice.len(), 1);
    assert_eq!(notice[0].subject, "Je wachtwoord is gewijzigd");
    assert!(notice[0].text_body.contains("Tijd: "));
    let sql = "SELECT count(*) FROM account_mails WHERE kind = 'login_alert'";
    assert_eq!(count(db, sql).await, 1);
    assert_eq!(sign_in(db, &old).await.err(), Some(AppError::Unauthorized));
    sign_in(db, &new).await.unwrap().signed_in().unwrap();
    assert_eq!(confirm(db, &token, &password()).await, Err(invalid()));
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_confirm_drops_the_other_reset_tokens() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    person(db, &password()).await;
    let mailer = MemoryMailer::new();
    let first = reset_token(db, &mailer).await;
    let second = reset_token(db, &mailer).await;
    assert_eq!(confirm(db, &first, &password()).await, Err(invalid()));
    let sql = "INSERT INTO account_tokens (token_hash, user_id, purpose, email, expires_at) \
               SELECT sha256('spare'::bytea), id, 'password_reset', email, \
               now() + interval '1 hour' FROM users";
    sqlx::query(sql).execute(db.pool()).await.unwrap();
    confirm(db, &second, &password()).await.unwrap();
    let sql = "SELECT count(*) FROM account_tokens WHERE used_at IS NULL";
    assert_eq!(count(db, sql).await, 0);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_new_passwords_go_through_the_screening() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let old = password();
    let user = person(db, &old).await;
    let mailer = MemoryMailer::new();
    let token = reset_token(db, &mailer).await;
    assert_eq!(
        field(confirm(db, &token, "short").await),
        ["password_length"]
    );
    assert_eq!(
        field(confirm(db, &token, &"a".repeat(14)).await),
        ["password_pattern"]
    );
    let named = format!("{}fictional", password().get(..8).unwrap());
    assert_eq!(
        field(confirm(db, &token, &named).await),
        ["password_context"]
    );
    let leaked = password();
    let digest = Sha1::digest(leaked.as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02X}")).collect();
    let path = std::env::temp_dir().join(format!("reset-breach-{}.txt", user.as_uuid()));
    std::fs::write(&path, format!("{hex}:3\n")).unwrap();
    let list = Arc::new(BreachList::open(&path).unwrap());
    let policy = PasswordPolicy::new("Test App", Some(list));
    let key = key();
    let answer = confirm_reset(db, &policy, Some(setup(&key)), &token, &leaked, &ctx()).await;
    std::fs::remove_file(&path).unwrap();
    assert_eq!(field(answer), ["password_breached"]);
    assert_eq!(count(db, "SELECT count(*) FROM sessions").await, 1);
    sign_in(db, &old).await.unwrap().signed_in().unwrap();
    confirm(db, &token, &password()).await.unwrap();
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_used_expired_foreign_and_stale_tokens_are_invalid() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    person(db, &password()).await;
    for bad in ["", "not-a-token", &Token::generate().encode()] {
        assert_eq!(confirm(db, bad, &password()).await, Err(invalid()), "{bad}");
    }
    let mailer = MemoryMailer::new();
    let token = reset_token(db, &mailer).await;
    let sql = "UPDATE account_tokens SET expires_at = now() - interval '1 second'";
    sqlx::query(sql).execute(db.pool()).await.unwrap();
    assert_eq!(confirm(db, &token, &password()).await, Err(invalid()));
    let token = reset_token(db, &mailer).await;
    let sql = "UPDATE users SET email = 'ann.new@example.com'";
    sqlx::query(sql).execute(db.pool()).await.unwrap();
    assert_eq!(confirm(db, &token, &password()).await, Err(invalid()));
    let sql = "UPDATE users SET email = 'ann@example.com'";
    sqlx::query(sql).execute(db.pool()).await.unwrap();
    let user: uuid::Uuid = sqlx::query_scalar("SELECT id FROM users")
        .fetch_one(db.pool())
        .await
        .unwrap();
    let user = UserId::from_uuid(user);
    auth::resend_verification(db, Some(setup(&key)), user)
        .await
        .unwrap();
    let verify = token_in(&deliver(db, &mailer).await[0], "verify-email");
    assert_eq!(confirm(db, &verify, &password()).await, Err(invalid()));
    assert_eq!(
        count(
            db,
            "SELECT count(*) FROM auth_events WHERE kind = 'password_reset'"
        )
        .await,
        0
    );
    confirm(db, &token, &password()).await.unwrap();
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_totp_is_still_required_after_a_reset() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    let user = person(db, &password()).await;
    let started = start_totp(db, Some(&key), user, "Test App").await.unwrap();
    let secret: [u8; 20] = base32_decode(&started.secret_base32)
        .unwrap()
        .try_into()
        .unwrap();
    let code = format_code(totp(&secret, current_step()));
    confirm_totp(db, Some(&key), user, &code, &ctx())
        .await
        .unwrap();
    let mailer = MemoryMailer::new();
    mark_verified(db, user).await.unwrap();
    let token = reset_token(db, &mailer).await;
    let new = password();
    confirm(db, &token, &new).await.unwrap();
    let outcome = sign_in(db, &new).await.unwrap();
    assert!(matches!(outcome, LoginOutcome::MfaRequired { .. }));
    test_db.drop_db().await.unwrap();
}
