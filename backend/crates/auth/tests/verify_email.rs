#![cfg(test)]

use std::net::IpAddr;

use auth::codes::{EMAIL_ALREADY_VERIFIED, TOKEN_INVALID};
use auth::{
    EventContext, MailSetup, PasswordPolicy, SignupInput, SignupOutcome, Token, deliver_due,
    email_verified, request_reset, resend_verification, signup, verify_email,
};
use config::DataKey;
use db::{Db, TestDb};
use kernel::{AppError, UserId};
use mail_transport::{Mailbox, MemoryMailer, OutgoingMail};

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
    let ip: IpAddr = "203.0.113.7".parse().unwrap();
    EventContext::new(ip, Some("Laptop/1.0"), false)
}

fn invalid() -> AppError {
    AppError::BadRequest {
        code: TOKEN_INVALID,
        message: "The link is invalid or has expired".into(),
    }
}

async fn person(db: &Db, mail: Option<MailSetup<'_>>) -> UserId {
    let input = SignupInput {
        email: ANN.into(),
        password: Token::generate().encode(),
        display_name: "Ann Fictional".into(),
        organization_name: "Fictional Works".into(),
    };
    let policy = PasswordPolicy::default();
    let mailed = mail.is_some();
    let outcome = signup(db, &policy, mail, input, &ctx()).await.unwrap();
    if !mailed {
        return outcome.signed_in().unwrap().user_id;
    }
    assert!(matches!(outcome, SignupOutcome::Pending));
    let sql = "SELECT id FROM users WHERE email = $1";
    let id = sqlx::query_scalar(sql).bind(ANN).fetch_one(db.pool()).await;
    UserId::from_uuid(id.unwrap())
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

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

async fn events(db: &Db, kind: &str) -> i64 {
    let sql = format!("SELECT count(*) FROM auth_events WHERE kind = '{kind}'");
    count(db, &sql).await
}

#[tokio::test]
async fn r3_signup_queues_one_verification_mail() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    let user = person(db, Some(setup(&key))).await;
    let sql = "SELECT count(*) FROM account_mails WHERE kind = 'verify_email' \
               AND to_address = 'ann@example.com' AND status = 'queued' AND attempts = 0 \
               AND subject = 'Bevestig je e-mailadres' AND sealed_body IS NOT NULL";
    assert_eq!(count(db, sql).await, 1);
    assert_eq!(count(db, "SELECT count(*) FROM account_mails").await, 1);
    let sql = "SELECT count(*) FROM account_tokens WHERE purpose = 'verify_email' \
               AND email = 'ann@example.com' AND used_at IS NULL \
               AND expires_at - created_at BETWEEN interval '23 hours 59 minutes' \
               AND interval '24 hours 1 minute'";
    assert_eq!(count(db, sql).await, 1);
    let mailer = MemoryMailer::new();
    let sent = deliver(db, &mailer).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].to, [ANN]);
    assert_eq!(sent[0].subject, "Bevestig je e-mailadres");
    assert_eq!(token_in(&sent[0], "verify-email").len(), 43);
    assert!(!email_verified(db, user).await.unwrap());
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5b_signup_without_a_setup_queues_nothing() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let user = person(db, None).await;
    assert_eq!(count(db, "SELECT count(*) FROM account_mails").await, 0);
    assert_eq!(count(db, "SELECT count(*) FROM account_tokens").await, 0);
    let resend = resend_verification(db, None, user).await;
    assert_eq!(resend, Err(AppError::Unavailable));
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_a_token_verifies_once() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    let user = person(db, Some(setup(&key))).await;
    let mailer = MemoryMailer::new();
    let token = token_in(&deliver(db, &mailer).await[0], "verify-email");
    verify_email(db, &token, &ctx()).await.unwrap();
    assert!(email_verified(db, user).await.unwrap());
    assert_eq!(events(db, "email_verified").await, 1);
    let sql = "SELECT count(*) FROM account_tokens WHERE used_at IS NOT NULL";
    assert_eq!(count(db, sql).await, 1);
    let reused = verify_email(db, &token, &ctx()).await;
    assert_eq!(reused, Err(invalid()));
    assert_eq!(events(db, "email_verified").await, 1);
    let unknown = Token::generate().encode();
    for bad in [unknown.as_str(), "not-a-token", ""] {
        assert_eq!(verify_email(db, bad, &ctx()).await, Err(invalid()), "{bad}");
    }
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_expired_tokens_are_invalid() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    let user = person(db, Some(setup(&key))).await;
    let mailer = MemoryMailer::new();
    let token = token_in(&deliver(db, &mailer).await[0], "verify-email");
    let sql = "UPDATE account_tokens SET expires_at = now() - interval '1 second'";
    sqlx::query(sql).execute(db.pool()).await.unwrap();
    assert_eq!(verify_email(db, &token, &ctx()).await, Err(invalid()));
    assert!(!email_verified(db, user).await.unwrap());
    assert_eq!(events(db, "email_verified").await, 0);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e1_a_changed_email_invalidates_the_token() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    let user = person(db, Some(setup(&key))).await;
    let mailer = MemoryMailer::new();
    let token = token_in(&deliver(db, &mailer).await[0], "verify-email");
    let sql = "UPDATE users SET email = 'ann.new@example.com'";
    sqlx::query(sql).execute(db.pool()).await.unwrap();
    assert_eq!(verify_email(db, &token, &ctx()).await, Err(invalid()));
    assert!(!email_verified(db, user).await.unwrap());
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_a_reset_token_does_not_verify() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    let user = person(db, None).await;
    request_reset(db, Some(setup(&key)), ANN, &ctx())
        .await
        .unwrap();
    let mailer = MemoryMailer::new();
    let token = token_in(&deliver(db, &mailer).await[0], "reset-password");
    assert_eq!(verify_email(db, &token, &ctx()).await, Err(invalid()));
    assert!(!email_verified(db, user).await.unwrap());
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_resend_replaces_the_token_and_is_throttled() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    let user = person(db, Some(setup(&key))).await;
    let mailer = MemoryMailer::new();
    let mut previous = token_in(&deliver(db, &mailer).await[0], "verify-email");
    for _ in 0..3 {
        resend_verification(db, Some(setup(&key)), user)
            .await
            .unwrap();
        let sent = deliver(db, &mailer).await;
        assert_eq!(sent.len(), 1);
        let token = token_in(&sent[0], "verify-email");
        assert_ne!(token, previous);
        assert_eq!(verify_email(db, &previous, &ctx()).await, Err(invalid()));
        previous = token;
    }
    let sql = "SELECT count(*) FROM account_tokens WHERE purpose = 'verify_email'";
    assert_eq!(count(db, sql).await, 1);
    let blocked = resend_verification(db, Some(setup(&key)), user).await;
    assert_eq!(blocked, Err(AppError::RateLimited));
    assert!(deliver(db, &mailer).await.is_empty());
    verify_email(db, &previous, &ctx()).await.unwrap();
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_resend_after_verification_conflicts() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let key = key();
    let user = person(db, Some(setup(&key))).await;
    let mailer = MemoryMailer::new();
    let token = token_in(&deliver(db, &mailer).await[0], "verify-email");
    verify_email(db, &token, &ctx()).await.unwrap();
    let again = resend_verification(db, Some(setup(&key)), user).await;
    let expected = AppError::Conflict {
        code: EMAIL_ALREADY_VERIFIED,
        message: "Email address is already verified".into(),
    };
    assert_eq!(again, Err(expected));
    assert!(deliver(db, &mailer).await.is_empty());
    let sql = "SELECT count(*) FROM login_attempts WHERE scope = 'verify_resend'";
    assert_eq!(count(db, sql).await, 0);
    test_db.drop_db().await.unwrap();
}
