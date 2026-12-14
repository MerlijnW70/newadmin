#![cfg(test)]

use std::net::{IpAddr, Ipv4Addr};

use auth::{
    EventContext, MailSetup, PasswordPolicy, SignupInput, SignupOutcome, Token, deliver_due, signup,
};
use config::DataKey;
use db::{Db, TestDb};
use kernel::AppError;
use mail_transport::{Mailbox, MemoryMailer, OutgoingMail};

const ORIGIN: &str = "https://app.example.com";
const IP: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 9));
const ROWS: &str = "SELECT (SELECT count(*) FROM users) * 1000000 \
                    + (SELECT count(*) FROM user_credentials) * 10000 \
                    + (SELECT count(*) FROM organizations) * 100 \
                    + (SELECT count(*) FROM memberships)";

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
    EventContext::new(IP, Some("Laptop/1.0"), false)
}

fn input(email: &str, password: &str, org: &str) -> SignupInput {
    SignupInput {
        email: email.into(),
        password: password.into(),
        display_name: "Ann Fictional".into(),
        organization_name: org.into(),
    }
}

async fn mailed(db: &Db, key: &DataKey, input: SignupInput) -> Result<SignupOutcome, AppError> {
    signup(
        db,
        &PasswordPolicy::default(),
        Some(setup(key)),
        input,
        &ctx(),
    )
    .await
}

async fn pending(db: &Db, key: &DataKey, email: &str) {
    let password = Token::generate().encode();
    let outcome = mailed(db, key, input(email, &password, "Fictional Works")).await;
    assert!(matches!(outcome, Ok(SignupOutcome::Pending)), "{outcome:?}");
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

async fn kinds(db: &Db) -> Vec<String> {
    let sql = "SELECT kind FROM account_mails ORDER BY seq, kind";
    sqlx::query_scalar(sql).fetch_all(db.pool()).await.unwrap()
}

async fn deliver(db: &Db) -> Vec<OutgoingMail> {
    let mailer = MemoryMailer::new();
    let from = Mailbox::address("noreply@example.com");
    deliver_due(db, &key(), &mailer, &from).await.unwrap();
    mailer.sent()
}

async fn hash(db: &Db) -> String {
    let sql = "SELECT password_hash FROM user_credentials";
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

async fn signup_events(db: &Db) -> i64 {
    let sql = "SELECT count(*) FROM auth_events e JOIN users u ON u.id = e.user_id \
               WHERE e.kind = 'signup_requested' AND e.ip = '192.0.2.9'::inet \
               AND u.email = 'ann@example.com' AND e.user_agent = 'Laptop/1.0'";
    count(db, sql).await
}

#[tokio::test]
async fn r2_e2_a_new_address_is_pending_unverified_and_gets_a_verification_mail() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let key = key();
    pending(db, &key, " Ann@Example.COM ").await;
    assert_eq!(count(db, ROWS).await, 1_010_101);
    let sql = "SELECT count(*) FROM users WHERE email = 'ann@example.com' \
               AND email_verified_at IS NULL";
    assert_eq!(count(db, sql).await, 1);
    let sql = "SELECT count(*) FROM memberships WHERE role = 'owner'";
    assert_eq!(count(db, sql).await, 1);
    assert_eq!(count(db, "SELECT count(*) FROM sessions").await, 0);
    assert_eq!(kinds(db).await, ["verify_email"]);
    let sql = "SELECT count(*) FROM account_tokens WHERE purpose = 'verify_email'";
    assert_eq!(count(db, sql).await, 1);
    assert_eq!(signup_events(db).await, 1);
    assert_eq!(count(db, "SELECT count(*) FROM auth_events").await, 1);
    let sql = "SELECT count(*) FROM login_attempts";
    assert_eq!(count(db, sql).await, 1);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r2_e2_an_existing_address_changes_nothing_and_gets_a_notice() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let key = key();
    let first = Token::generate().encode();
    let made = signup(
        db,
        &PasswordPolicy::default(),
        None,
        input("ann@example.com", &first, "Fictional Works"),
        &ctx(),
    )
    .await
    .unwrap()
    .signed_in()
    .unwrap();
    sqlx::query("UPDATE users SET locale = 'en'")
        .execute(db.pool())
        .await
        .unwrap();
    let before = hash(db).await;
    let sessions = count(db, "SELECT count(*) FROM sessions").await;
    let second = Token::generate().encode();
    let outcome = mailed(db, &key, input(" ANN@example.com ", &second, "Other Works")).await;
    assert!(matches!(outcome, Ok(SignupOutcome::Pending)), "{outcome:?}");
    assert_eq!(count(db, ROWS).await, 1_010_101);
    assert_eq!(hash(db).await, before);
    assert_eq!(count(db, "SELECT count(*) FROM sessions").await, sessions);
    let sql = "SELECT count(*) FROM organizations WHERE name = 'Fictional Works'";
    assert_eq!(count(db, sql).await, 1);
    assert_eq!(kinds(db).await, ["signup_existing"]);
    assert_eq!(count(db, "SELECT count(*) FROM account_tokens").await, 0);
    let sql = "SELECT count(*) FROM auth_events e WHERE e.kind = 'signup_requested' \
               AND e.user_id = $1";
    let mine: i64 = sqlx::query_scalar(sql)
        .bind(made.user_id.as_uuid())
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(mine, 1);
    assert_eq!(signup_events(db).await, 1);
    let sent = deliver(db).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].to, ["ann@example.com"]);
    assert_eq!(sent[0].subject, "Attempt to create an account");
    let body = &sent[0].text_body;
    assert!(
        body.contains("\n\nhttps://app.example.com/login\n\n"),
        "{body}"
    );
    assert!(
        body.contains("\n\nhttps://app.example.com/reset-password\n\n"),
        "{body}"
    );
    assert!(!body.contains("#token="), "{body}");
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r2_the_notice_uses_the_dutch_default_locale() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let key = key();
    pending(db, &key, "ann@example.com").await;
    deliver(db).await;
    pending(db, &key, "ann@example.com").await;
    let sent = deliver(db).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].subject, "Poging om een account aan te maken");
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r2_notices_are_limited_to_three_per_24_hours() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let key = key();
    pending(db, &key, "ann@example.com").await;
    for _ in 0..5 {
        pending(db, &key, "Ann@example.com").await;
    }
    let notices = "SELECT count(*) FROM account_mails WHERE kind = 'signup_existing'";
    assert_eq!(count(db, notices).await, 3);
    let sql = "SELECT count(*) FROM login_attempts WHERE scope = 'signup_existing'";
    assert_eq!(count(db, sql).await, 3);
    assert_eq!(signup_events(db).await, 6);
    let shift = "UPDATE login_attempts SET attempted_at = now() - interval '23 hours 59 minutes'";
    sqlx::query(shift).execute(db.pool()).await.unwrap();
    pending(db, &key, "ann@example.com").await;
    assert_eq!(count(db, notices).await, 3);
    let shift = "UPDATE login_attempts SET attempted_at = now() - interval '24 hours 1 minute'";
    sqlx::query(shift).execute(db.pool()).await.unwrap();
    pending(db, &key, "ann@example.com").await;
    assert_eq!(count(db, notices).await, 4);
    assert_eq!(count(db, ROWS).await, 1_010_101);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e1_an_unverified_address_is_treated_as_existing() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let key = key();
    pending(db, &key, "ann@example.com").await;
    let before = hash(db).await;
    let token = "SELECT token_hash FROM account_tokens";
    let token_before: Vec<u8> = sqlx::query_scalar(token)
        .fetch_one(db.pool())
        .await
        .unwrap();
    pending(db, &key, "ann@example.com").await;
    assert_eq!(count(db, ROWS).await, 1_010_101);
    assert_eq!(hash(db).await, before);
    assert_eq!(kinds(db).await, ["verify_email", "signup_existing"]);
    let token_after: Vec<u8> = sqlx::query_scalar(token)
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(token_after, token_before);
    let sql = "SELECT count(*) FROM users WHERE email_verified_at IS NULL";
    assert_eq!(count(db, sql).await, 1);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r2_validation_is_the_same_for_new_and_existing_addresses() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let key = key();
    pending(db, &key, "ann@example.com").await;
    let rows = count(db, ROWS).await;
    let mails = count(db, "SELECT count(*) FROM account_mails").await;
    let events = count(db, "SELECT count(*) FROM auth_events").await;
    let mut errors = Vec::new();
    for email in ["ann@example.com", "new@example.com"] {
        for (password, org) in [("short", "Fictional Works"), ("long enough pass", "")] {
            let result = mailed(db, &key, input(email, password, org)).await;
            let Err(AppError::Validation { fields }) = result else {
                unreachable!("invalid input must fail validation");
            };
            let codes: Vec<(String, &str)> = fields
                .into_iter()
                .map(|f| (f.field, f.code.as_str()))
                .collect();
            errors.push(codes);
        }
    }
    assert_eq!(errors[0], errors[2]);
    assert_eq!(errors[1], errors[3]);
    assert_eq!(errors[0], [("password".to_string(), "password_length")]);
    assert_eq!(
        errors[1],
        [("organization_name".to_string(), "invalid_length")]
    );
    assert_eq!(count(db, ROWS).await, rows);
    assert_eq!(count(db, "SELECT count(*) FROM account_mails").await, mails);
    assert_eq!(count(db, "SELECT count(*) FROM auth_events").await, events);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e3_concurrent_signups_for_one_new_address_make_one_account() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let key = key();
    let one = input("ann@example.com", &Token::generate().encode(), "One Works");
    let two = input("ann@example.com", &Token::generate().encode(), "Two Works");
    let (a, b) = tokio::join!(mailed(db, &key, one), mailed(db, &key, two));
    assert!(matches!(a, Ok(SignupOutcome::Pending)), "{a:?}");
    assert!(matches!(b, Ok(SignupOutcome::Pending)), "{b:?}");
    assert_eq!(count(db, ROWS).await, 1_010_101);
    assert_eq!(kinds(db).await.len(), 2);
    let sql = "SELECT count(*) FROM account_mails WHERE kind = 'verify_email'";
    assert_eq!(count(db, sql).await, 1);
    assert_eq!(signup_events(db).await, 2);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e4_the_eleventh_mailed_signup_from_one_address_is_refused_without_mail() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let key = key();
    for n in 0..10 {
        pending(db, &key, &format!("person{n}@example.com")).await;
    }
    let rows = count(db, ROWS).await;
    let mails = kinds(db).await;
    assert_eq!(mails.len(), 10);
    let password = Token::generate().encode();
    let refused = mailed(db, &key, input("eleven@example.com", &password, "Acme")).await;
    assert_eq!(refused.err(), Some(AppError::RateLimited));
    assert_eq!(count(db, ROWS).await, rows);
    assert_eq!(kinds(db).await, mails);
    test.drop_db().await.unwrap();
}
