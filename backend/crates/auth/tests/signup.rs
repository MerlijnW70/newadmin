#![cfg(test)]

use std::net::{IpAddr, Ipv4Addr};
use std::sync::LazyLock;

use auth::{
    EventContext, PasswordPolicy, SignupInput, SignupResult, Token, resolve_session, signup,
    verify_password,
};
use db::{Db, TestDb};
use kernel::AppError;

const PASSWORD: &str = "correct horse battery";
const IP: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7));
static CX: LazyLock<EventContext> = LazyLock::new(|| EventContext::new(IP, None, false));

fn input(email: &str, org: &str) -> SignupInput {
    SignupInput {
        email: email.into(),
        password: PASSWORD.into(),
        display_name: "Ann".into(),
        organization_name: org.into(),
    }
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

async fn on_session(db: &Db, token: &Token, sql: &str) -> bool {
    let mut tx = db.system_tx().await.unwrap();
    let value: bool = sqlx::query_scalar(sql)
        .bind(token.hash().as_slice())
        .fetch_one(tx.conn())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    value
}

async fn signed_up(db: &Db, email: &str) -> SignupResult {
    signup(
        db,
        &PasswordPolicy::default(),
        None,
        input(email, "Acme"),
        &CX,
    )
    .await
    .unwrap()
    .signed_in()
    .unwrap()
}

#[tokio::test]
async fn e4_signup_creates_user_org_owner_and_session() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let result = signup(
        db,
        &PasswordPolicy::default(),
        None,
        input("  Ann@Example.COM ", " Acme "),
        &CX,
    )
    .await
    .unwrap()
    .signed_in()
    .unwrap();
    assert_eq!(count(db, "SELECT count(*) FROM users").await, 1);
    assert_eq!(count(db, "SELECT count(*) FROM user_credentials").await, 1);
    assert_eq!(count(db, "SELECT count(*) FROM organizations").await, 1);
    assert_eq!(
        count(db, "SELECT count(*) FROM memberships WHERE role = 'owner'").await,
        1
    );
    assert_eq!(count(db, "SELECT count(*) FROM memberships").await, 1);
    let (email, slug, name): (String, String, String) = sqlx::query_as(
        "SELECT u.email::text, o.slug::text, o.name FROM users u \
         JOIN memberships m ON m.user_id = u.id JOIN organizations o ON o.id = m.organization_id \
         WHERE u.id = $1 AND o.id = $2",
    )
    .bind(result.user_id.as_uuid())
    .bind(result.organization_id.as_uuid())
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(
        (email.as_str(), slug.as_str(), name.as_str()),
        ("ann@example.com", "acme", "Acme")
    );
    let stored: String = sqlx::query_scalar("SELECT password_hash FROM user_credentials")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(verify_password(PASSWORD.into(), stored).await, Ok(true));
    let info = resolve_session(db, &result.session.token)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(info.user_id, result.user_id);
    assert_eq!(info.active_organization_id, Some(result.organization_id));
    assert_eq!(info.csrf_hash, result.session.csrf.hash());
    let hashes: Vec<Vec<u8>> = sqlx::query_scalar("SELECT token_hash FROM sessions")
        .fetch_all(db.pool())
        .await
        .unwrap();
    assert_eq!(hashes, vec![result.session.token.hash().to_vec()]);
    assert!(hashes.iter().all(|h| h != result.session.token.as_bytes()));
    let csrf_plain = count(
        db,
        "SELECT count(*) FROM sessions WHERE csrf_hash = token_hash",
    )
    .await;
    assert_eq!(csrf_plain, 0);
    let token = &result.session.token;
    let ttl =
        "SELECT expires_at - created_at = interval '30 days' FROM sessions WHERE token_hash = $1";
    assert!(on_session(db, token, ttl).await);
    assert_eq!(count(db, "SELECT count(*) FROM account_mails").await, 0);
    assert_eq!(count(db, "SELECT count(*) FROM auth_events").await, 0);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e5_duplicate_email_and_shared_org_names() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let first = signed_up(db, "ann@example.com").await;
    let again = signup(
        db,
        &PasswordPolicy::default(),
        None,
        input("ANN@example.com", "Other"),
        &CX,
    )
    .await;
    let Err(AppError::Conflict { code, .. }) = again else {
        unreachable!("duplicate email must conflict");
    };
    assert_eq!(code, "email_taken");
    assert_eq!(count(db, "SELECT count(*) FROM organizations").await, 1);
    let second = signed_up(db, "bob@example.com").await;
    assert_ne!(first.organization_id, second.organization_id);
    let slugs: Vec<String> =
        sqlx::query_scalar("SELECT slug::text FROM organizations ORDER BY seq")
            .fetch_all(db.pool())
            .await
            .unwrap();
    assert_eq!(slugs[0], "acme");
    assert_eq!(slugs[1].len(), 11);
    assert!(slugs[1].starts_with("acme-"), "{}", slugs[1]);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e6_validation_lists_every_failing_field() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let mut bad = input("not-an-email", "Acme");
    bad.password = "short".into();
    let Err(AppError::Validation { fields }) =
        signup(db, &PasswordPolicy::default(), None, bad, &CX).await
    else {
        unreachable!("invalid input must fail validation");
    };
    let names: Vec<&str> = fields.iter().map(|f| f.field.as_str()).collect();
    assert_eq!(names, vec!["email", "password"]);
    assert_eq!(count(db, "SELECT count(*) FROM users").await, 0);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e4_the_eleventh_signup_from_one_address_within_an_hour_is_refused() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    for n in 0..10 {
        signed_up(db, &format!("person{n}@example.com")).await;
    }
    let refused = signup(
        db,
        &PasswordPolicy::default(),
        None,
        input("eleven@example.com", "Acme"),
        &CX,
    )
    .await;
    assert_eq!(refused.err(), Some(AppError::RateLimited));
    assert_eq!(count(db, "SELECT count(*) FROM users").await, 10);
    assert_eq!(count(db, "SELECT count(*) FROM organizations").await, 10);
    let rows = "SELECT count(*) FROM login_attempts WHERE scope = 'signup'";
    assert_eq!(count(db, rows).await, 10);
    let elsewhere = EventContext::new(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 7)), None, false);
    signup(
        db,
        &PasswordPolicy::default(),
        None,
        input("eleven@example.com", "Acme"),
        &elsewhere,
    )
    .await
    .unwrap()
    .signed_in()
    .unwrap();
    assert_eq!(count(db, "SELECT count(*) FROM users").await, 11);
    sqlx::query(
        "UPDATE login_attempts SET attempted_at = now() - interval '61 minutes' \
         WHERE id = (SELECT min(id) FROM login_attempts WHERE scope = 'signup')",
    )
    .execute(db.pool())
    .await
    .unwrap();
    signed_up(db, "later@example.com").await;
    assert_eq!(count(db, "SELECT count(*) FROM users").await, 12);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e4_an_invalid_signup_takes_no_slot() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let invalid = signup(
        db,
        &PasswordPolicy::default(),
        None,
        input("not-an-email", "Acme"),
        &CX,
    )
    .await;
    assert!(matches!(invalid, Err(AppError::Validation { .. })));
    assert_eq!(count(db, "SELECT count(*) FROM login_attempts").await, 0);
    test.drop_db().await.unwrap();
}
