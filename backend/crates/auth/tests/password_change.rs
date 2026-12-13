#![cfg(test)]

use std::net::IpAddr;

use auth::codes::{CURRENT_PASSWORD_INVALID, PASSWORD_LENGTH, PASSWORD_UNCHANGED};
use auth::throttle::password_change_key;
use auth::{
    ChangePassword, EventContext, LoginInput, LoginResult, PasswordPolicy, SignupInput,
    SignupResult, Token, change_password, login, resolve_session, revoke_session, signup,
    verify_password,
};
use db::{Db, TestDb};
use kernel::Code;
use kernel::{AppError, FieldError, UserId};

const PASSWORD: &str = "correct horse battery";
const NEW: &str = "fresh staple guitar";
const WRONG: &str = "wrong password!";
const ANN: &str = "ann@example.com";

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn ctx() -> EventContext {
    EventContext::new(ip("198.51.100.4"), Some("Fictional/2.0"), true)
}

async fn person(db: &Db, email: &str) -> SignupResult {
    let input = SignupInput {
        email: email.into(),
        password: PASSWORD.into(),
        display_name: "Ann Fictional".into(),
        organization_name: "Fictional Works".into(),
    };
    signup(
        db,
        &PasswordPolicy::default(),
        None,
        input,
        &EventContext::new(ip("192.0.2.10"), None, false),
    )
    .await
    .unwrap()
    .signed_in()
    .unwrap()
}

async fn sign_in(db: &Db, email: &str, password: &str, device: Option<Token>) -> LoginResult {
    try_sign_in(db, email, password, device).await.unwrap()
}

async fn try_sign_in(
    db: &Db,
    email: &str,
    password: &str,
    device: Option<Token>,
) -> Result<LoginResult, AppError> {
    let input = LoginInput {
        email: email.into(),
        password: password.into(),
        ip: ip("192.0.2.11"),
        user_agent: None,
        device,
    };
    login(db, None, input).await?.signed_in()
}

async fn change(db: &Db, user: UserId, token: &Token, current: &str, new: &str) -> AppError {
    match attempt(db, user, token, current, new).await {
        Ok(()) => AppError::Internal("the change succeeded".into()),
        Err(error) => error,
    }
}

async fn attempt(
    db: &Db,
    user: UserId,
    token: &Token,
    current: &str,
    new: &str,
) -> Result<(), AppError> {
    let input = ChangePassword {
        user,
        session_token: token,
        current: current.into(),
        new: new.into(),
        ctx: ctx(),
    };
    change_password(db, &PasswordPolicy::default(), input).await
}

fn invalid(field: &str, code: Code, message: &str) -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: field.into(),
            code,
            detail: None,
            message: message.into(),
        }],
    }
}

fn wrong_current() -> AppError {
    invalid(
        "current_password",
        CURRENT_PASSWORD_INVALID,
        "Current password is incorrect",
    )
}

async fn count(db: &Db, sql: &str, user: UserId) -> i64 {
    let query = sqlx::query_scalar(sql).bind(user.as_uuid());
    query.fetch_one(db.pool()).await.unwrap()
}

async fn stored(db: &Db, user: UserId) -> String {
    let sql = "SELECT password_hash FROM user_credentials WHERE user_id = $1";
    let query = sqlx::query_scalar(sql).bind(user.as_uuid());
    query.fetch_one(db.pool()).await.unwrap()
}

async fn events(db: &Db, user: UserId, kind: &str) -> i64 {
    let sql = "SELECT count(*) FROM auth_events WHERE user_id = $1 AND kind = $2";
    let query = sqlx::query_scalar(sql).bind(user.as_uuid()).bind(kind);
    query.fetch_one(db.pool()).await.unwrap()
}

async fn failures(db: &Db, user: UserId) -> i64 {
    let sql =
        "SELECT count(*) FROM login_attempts WHERE scope = 'password_change' AND key_hash = $1";
    let key = password_change_key(user);
    let query = sqlx::query_scalar(sql).bind(key.to_vec());
    query.fetch_one(db.pool()).await.unwrap()
}

async fn has_device(db: &Db, token: &Token) -> bool {
    let sql = "SELECT EXISTS (SELECT 1 FROM trusted_devices WHERE token_hash = $1)";
    let query = sqlx::query_scalar(sql).bind(token.hash().to_vec());
    query.fetch_one(db.pool()).await.unwrap()
}

async fn live(db: &Db, token: &Token) -> bool {
    resolve_session(db, token).await.unwrap().is_some()
}

const SESSIONS: &str = "SELECT count(*) FROM sessions WHERE user_id = $1";
const DEVICES: &str = "SELECT count(*) FROM trusted_devices WHERE user_id = $1";

#[tokio::test]
async fn e1_a_password_change_keeps_only_the_current_session_and_device() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, ANN).await;
    revoke_session(db, &ann.session.token).await.unwrap();
    let a = sign_in(db, ANN, PASSWORD, None).await;
    let b = sign_in(db, ANN, PASSWORD, None).await;
    let (da, db_token) = (a.device.unwrap(), b.device.unwrap());
    let c = sign_in(db, ANN, PASSWORD, Some(db_token.clone())).await;
    assert!(c.device.is_none());
    let bob = person(db, "bob@example.com").await;
    let bob_login = sign_in(db, "bob@example.com", PASSWORD, None).await;
    let bob_device = bob_login.device.unwrap();
    assert_eq!(count(db, SESSIONS, ann.user_id).await, 3);
    assert_eq!(count(db, DEVICES, ann.user_id).await, 2);
    let old_hash = stored(db, ann.user_id).await;
    sqlx::query("UPDATE user_credentials SET updated_at = now() - interval '1 day'")
        .execute(db.pool())
        .await
        .unwrap();
    attempt(db, ann.user_id, &a.session.token, PASSWORD, NEW)
        .await
        .unwrap();
    assert!(live(db, &a.session.token).await);
    assert!(!live(db, &b.session.token).await);
    assert!(!live(db, &c.session.token).await);
    assert_eq!(count(db, SESSIONS, ann.user_id).await, 1);
    assert!(has_device(db, &da).await);
    assert!(!has_device(db, &db_token).await);
    assert_eq!(count(db, DEVICES, ann.user_id).await, 1);
    assert!(live(db, &bob.session.token).await);
    assert!(live(db, &bob_login.session.token).await);
    assert!(has_device(db, &bob_device).await);
    let new_hash = stored(db, ann.user_id).await;
    assert_ne!(new_hash, old_hash);
    assert!(new_hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
    assert_eq!(verify_password(NEW.into(), new_hash).await, Ok(true));
    let fresh = "SELECT count(*) FROM user_credentials \
                 WHERE user_id = $1 AND updated_at > now() - interval '1 minute'";
    assert_eq!(count(db, fresh, ann.user_id).await, 1);
    let old = try_sign_in(db, ANN, PASSWORD, None).await;
    assert_eq!(old.err(), Some(AppError::Unauthorized));
    sign_in(db, ANN, NEW, None).await;
    assert_eq!(events(db, ann.user_id, "password_changed").await, 1);
    let sql = "SELECT host(ip) || ' ' || user_agent || ' ' || device FROM auth_events \
               WHERE user_id = $1 AND kind = 'password_changed'";
    let query = sqlx::query_scalar::<_, String>(sql).bind(ann.user_id.as_uuid());
    let described = query.fetch_one(db.pool()).await.unwrap();
    assert_eq!(described, "198.51.100.4 Fictional/2.0 true");
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn a_session_without_a_device_ends_every_device() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, ANN).await;
    let first = sign_in(db, ANN, PASSWORD, None).await;
    sign_in(db, ANN, PASSWORD, None).await;
    assert_eq!(count(db, DEVICES, ann.user_id).await, 2);
    attempt(db, ann.user_id, &ann.session.token, PASSWORD, NEW)
        .await
        .unwrap();
    assert_eq!(count(db, DEVICES, ann.user_id).await, 0);
    assert!(!live(db, &first.session.token).await);
    assert!(live(db, &ann.session.token).await);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_five_wrong_passwords_throttle_the_sixth_attempt() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, ANN).await;
    let bob = person(db, "bob@example.com").await;
    let token = &ann.session.token;
    for round in 1..=5 {
        let error = change(db, ann.user_id, token, WRONG, NEW).await;
        assert_eq!(error, wrong_current());
        assert_eq!(failures(db, ann.user_id).await, round);
        assert_eq!(
            events(db, ann.user_id, "password_change_failed").await,
            round
        );
    }
    let blocked = change(db, ann.user_id, token, PASSWORD, NEW).await;
    assert_eq!(blocked, AppError::RateLimited);
    assert_eq!(failures(db, ann.user_id).await, 5);
    assert_eq!(events(db, ann.user_id, "login_throttled").await, 1);
    assert_eq!(events(db, ann.user_id, "password_changed").await, 0);
    let unchanged = stored(db, ann.user_id).await;
    assert_eq!(verify_password(PASSWORD.into(), unchanged).await, Ok(true));
    attempt(db, bob.user_id, &bob.session.token, PASSWORD, NEW)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE login_attempts SET attempted_at = now() - interval '16 minutes' \
         WHERE id = (SELECT min(id) FROM login_attempts WHERE scope = 'password_change')",
    )
    .execute(db.pool())
    .await
    .unwrap();
    attempt(db, ann.user_id, token, PASSWORD, NEW)
        .await
        .unwrap();
    assert_eq!(failures(db, ann.user_id).await, 0);
    assert_eq!(events(db, ann.user_id, "password_changed").await, 1);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e3_the_same_password_is_rejected_and_changes_nothing() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, ANN).await;
    let other = sign_in(db, ANN, PASSWORD, None).await;
    let before = stored(db, ann.user_id).await;
    let error = change(db, ann.user_id, &ann.session.token, PASSWORD, PASSWORD).await;
    let message = "New password must differ from the current password";
    assert_eq!(error, invalid("password", PASSWORD_UNCHANGED, message));
    assert_eq!(stored(db, ann.user_id).await, before);
    assert!(live(db, &other.session.token).await);
    assert_eq!(count(db, SESSIONS, ann.user_id).await, 2);
    assert_eq!(count(db, DEVICES, ann.user_id).await, 1);
    assert_eq!(failures(db, ann.user_id).await, 0);
    assert_eq!(events(db, ann.user_id, "password_changed").await, 0);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn invalid_new_passwords_and_wrong_current_passwords_fail() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, ANN).await;
    let other = sign_in(db, ANN, PASSWORD, None).await;
    let token = &ann.session.token;
    let before = stored(db, ann.user_id).await;
    let short = change(db, ann.user_id, token, PASSWORD, "short").await;
    let length = "Password must be 12 to 128 characters";
    assert_eq!(short, invalid("password", PASSWORD_LENGTH, length));
    assert_eq!(failures(db, ann.user_id).await, 0);
    let both = change(db, ann.user_id, token, WRONG, "short").await;
    assert_eq!(both, wrong_current());
    assert_eq!(failures(db, ann.user_id).await, 1);
    assert_eq!(events(db, ann.user_id, "password_change_failed").await, 1);
    let sql = "SELECT host(ip) || ' ' || user_agent || ' ' || device FROM auth_events \
               WHERE user_id = $1 AND kind = 'password_change_failed'";
    let query = sqlx::query_scalar::<_, String>(sql).bind(ann.user_id.as_uuid());
    let described = query.fetch_one(db.pool()).await.unwrap();
    assert_eq!(described, "198.51.100.4 Fictional/2.0 true");
    assert_eq!(stored(db, ann.user_id).await, before);
    assert!(live(db, &other.session.token).await);
    assert_eq!(events(db, ann.user_id, "password_changed").await, 0);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn a_user_without_a_password_cannot_change_it() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, ANN).await;
    sqlx::query("DELETE FROM user_credentials WHERE user_id = $1")
        .bind(ann.user_id.as_uuid())
        .execute(db.pool())
        .await
        .unwrap();
    let error = change(db, ann.user_id, &ann.session.token, PASSWORD, NEW).await;
    assert_eq!(error, AppError::Unauthorized);
    assert_eq!(failures(db, ann.user_id).await, 0);
    test.drop_db().await.unwrap();
}
