#![cfg(test)]

use std::net::IpAddr;

use auth::codes::{CURRENT_PASSWORD_INVALID, MFA_CODE_INVALID, MFA_CODE_REQUIRED, MFA_UNAVAILABLE};
use auth::mfa::current_step;
use auth::throttle::{mfa_key, reauth_key};
use auth::totp::{base32_decode, format_code, totp};
use auth::{
    EventContext, LoginInput, PasswordPolicy, RecoveryCodes, SignupInput, Token, confirm_totp,
    login, reauthenticate, resolve_session, revoke_session, rotate, signup, start_totp,
};
use config::DataKey;
use db::{Db, TestDb};
use kernel::Code;
use kernel::{AppError, FieldError, UserId};

const PASSWORD: &str = "correct horse battery";

fn key() -> DataKey {
    DataKey::new(*b"test-key-test-key-test-key-test!")
}

fn ctx() -> EventContext {
    let ip: IpAddr = "203.0.113.9".parse().unwrap();
    EventContext::new(ip, Some("Fictional/5.0"), false)
}

struct Person {
    user: UserId,
    token: Token,
}

async fn person(db: &Db, email: &str) -> Person {
    let input = SignupInput {
        email: email.into(),
        password: PASSWORD.into(),
        display_name: "Kim Fictional".into(),
        organization_name: "Fictional Works".into(),
    };
    let made = signup(db, &PasswordPolicy::default(), None, input, &ctx())
        .await
        .unwrap()
        .signed_in()
        .unwrap();
    Person {
        user: made.user_id,
        token: made.session.token,
    }
}

async fn second_session(db: &Db, email: &str) -> Token {
    let input = LoginInput {
        email: email.into(),
        password: PASSWORD.into(),
        ip: "203.0.113.9".parse().unwrap(),
        user_agent: None,
        device: None,
    };
    login(db, None, input)
        .await
        .unwrap()
        .signed_in()
        .unwrap()
        .session
        .token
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
    let codes = confirm_totp(db, Some(&key()), user, &code, &ctx())
        .await
        .unwrap();
    sqlx::query("UPDATE user_totp SET last_step = NULL WHERE user_id = $1")
        .bind(user.as_uuid())
        .execute(db.pool())
        .await
        .unwrap();
    (secret, codes)
}

async fn age(db: &Db, token: &Token) {
    sqlx::query(
        "UPDATE sessions SET authenticated_at = now() - interval '11 minutes' \
         WHERE token_hash = $1",
    )
    .bind(token.hash().as_slice())
    .execute(db.pool())
    .await
    .unwrap();
}

async fn fresh(db: &Db, token: &Token) -> bool {
    resolve_session(db, token).await.unwrap().unwrap().fresh
}

async fn stamp(db: &Db, token: &Token) -> String {
    sqlx::query_scalar("SELECT authenticated_at::text FROM sessions WHERE token_hash = $1")
        .bind(token.hash().as_slice())
        .fetch_one(db.pool())
        .await
        .unwrap()
}

async fn events(db: &Db, user: UserId, kind: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM auth_events WHERE user_id = $1 AND kind = $2")
        .bind(user.as_uuid())
        .bind(kind)
        .fetch_one(db.pool())
        .await
        .unwrap()
}

async fn failures(db: &Db, scope: &str, hash: [u8; 32]) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM login_attempts WHERE scope = $1 AND key_hash = $2")
        .bind(scope)
        .bind(hash.as_slice())
        .fetch_one(db.pool())
        .await
        .unwrap()
}

async fn reauth_failures(db: &Db, user: UserId) -> i64 {
    failures(db, "reauth", reauth_key(user)).await
}

fn field_error(field: &str, code: Code, message: &str) -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: field.into(),
            code,
            detail: None,
            message: message.into(),
        }],
    }
}

fn wrong_password() -> AppError {
    let message = "Current password is incorrect";
    field_error("current_password", CURRENT_PASSWORD_INVALID, message)
}

fn code_required() -> AppError {
    field_error("code", MFA_CODE_REQUIRED, "A two-factor code is required")
}

fn wrong_code() -> AppError {
    field_error("code", MFA_CODE_INVALID, "The code is not valid")
}

async fn run(db: &Db, who: &Person, password: &str, code: Option<&str>) -> Result<(), AppError> {
    let data_key = key();
    let code = code.map(str::to_string);
    reauthenticate(
        db,
        Some(&data_key),
        who.user,
        &who.token,
        password,
        code,
        &ctx(),
    )
    .await
}

#[tokio::test]
async fn r2_new_sessions_are_fresh_and_rotate_keeps_the_stamp() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    assert!(fresh(db, &ann.token).await);
    let other = second_session(db, "ann@example.com").await;
    assert!(fresh(db, &other).await);
    age(db, &ann.token).await;
    assert!(!fresh(db, &ann.token).await);
    let before = stamp(db, &ann.token).await;
    let rotated = rotate(db, &ann.token).await.unwrap();
    assert_eq!(stamp(db, &rotated.token).await, before);
    assert!(!fresh(db, &rotated.token).await);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_the_right_password_refreshes_the_session() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    age(db, &ann.token).await;
    assert_eq!(
        run(db, &ann, "wrong password!", None).await,
        Err(wrong_password())
    );
    assert!(!fresh(db, &ann.token).await);
    assert_eq!(reauth_failures(db, ann.user).await, 1);
    assert_eq!(events(db, ann.user, "reauth_failed").await, 1);
    assert_eq!(events(db, ann.user, "reauthenticated").await, 0);
    assert_eq!(run(db, &ann, PASSWORD, Some("123456")).await, Ok(()));
    assert!(fresh(db, &ann.token).await);
    assert_eq!(reauth_failures(db, ann.user).await, 0);
    assert_eq!(events(db, ann.user, "reauthenticated").await, 1);
    assert_eq!(events(db, ann.user, "reauth_failed").await, 1);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_five_failures_block_before_the_password_is_checked() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let bob = person(db, "bob@example.com").await;
    age(db, &ann.token).await;
    for _ in 0..5 {
        assert_eq!(
            run(db, &ann, "wrong password!", None).await,
            Err(wrong_password())
        );
    }
    assert_eq!(reauth_failures(db, ann.user).await, 5);
    assert_eq!(events(db, ann.user, "login_throttled").await, 0);
    let blocked = run(db, &ann, PASSWORD, None).await;
    assert_eq!(blocked, Err(AppError::RateLimited));
    assert_eq!(events(db, ann.user, "login_throttled").await, 1);
    assert_eq!(events(db, ann.user, "reauth_failed").await, 5);
    assert_eq!(reauth_failures(db, ann.user).await, 5);
    assert!(!fresh(db, &ann.token).await);
    assert_eq!(run(db, &bob, PASSWORD, None).await, Ok(()));
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_totp_users_need_a_valid_unused_code() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let (secret, _) = enable(db, ann.user).await;
    age(db, &ann.token).await;
    assert_eq!(run(db, &ann, PASSWORD, None).await, Err(code_required()));
    assert_eq!(
        run(db, &ann, PASSWORD, Some(" ")).await,
        Err(code_required())
    );
    let code = format_code(totp(&secret, current_step()));
    let wrong = run(db, &ann, "wrong password!", Some(&code)).await;
    assert_eq!(wrong, Err(wrong_password()));
    let other = format_code((totp(&secret, current_step()) + 500_000) % 1_000_000);
    assert_eq!(
        run(db, &ann, PASSWORD, Some(&other)).await,
        Err(wrong_code())
    );
    assert_eq!(reauth_failures(db, ann.user).await, 4);
    assert_eq!(events(db, ann.user, "reauth_failed").await, 4);
    assert_eq!(failures(db, "mfa", mfa_key(ann.user)).await, 0);
    assert!(!fresh(db, &ann.token).await);
    assert_eq!(run(db, &ann, PASSWORD, Some(&code)).await, Ok(()));
    assert!(fresh(db, &ann.token).await);
    assert_eq!(reauth_failures(db, ann.user).await, 0);
    age(db, &ann.token).await;
    let replay = run(db, &ann, PASSWORD, Some(&code)).await;
    assert_eq!(replay, Err(wrong_code()));
    assert!(!fresh(db, &ann.token).await);
    assert_eq!(events(db, ann.user, "reauthenticated").await, 1);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_a_recovery_code_works_once() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let (_, codes) = enable(db, ann.user).await;
    age(db, &ann.token).await;
    let recovery = codes.codes[3].to_lowercase();
    assert_eq!(run(db, &ann, PASSWORD, Some(&recovery)).await, Ok(()));
    assert!(fresh(db, &ann.token).await);
    age(db, &ann.token).await;
    let again = run(db, &ann, PASSWORD, Some(&recovery)).await;
    assert_eq!(again, Err(wrong_code()));
    let used: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM recovery_codes WHERE user_id = $1 AND used_at IS NOT NULL",
    )
    .bind(ann.user.as_uuid())
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(used, 1);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_without_the_data_key_a_code_cannot_be_checked() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let (secret, _) = enable(db, ann.user).await;
    age(db, &ann.token).await;
    let code = format_code(totp(&secret, current_step()));
    let token = &ann.token;
    let missing = reauthenticate(db, None, ann.user, token, PASSWORD, None, &ctx()).await;
    assert_eq!(missing, Err(code_required()));
    let given = Some(code.clone());
    let refused = reauthenticate(db, None, ann.user, token, PASSWORD, given, &ctx()).await;
    let unavailable = AppError::ServiceUnavailable {
        code: MFA_UNAVAILABLE,
    };
    assert_eq!(refused, Err(unavailable));
    assert_eq!(reauth_failures(db, ann.user).await, 2);
    assert_eq!(events(db, ann.user, "reauth_failed").await, 2);
    assert!(!fresh(db, token).await);
    assert_eq!(run(db, &ann, PASSWORD, Some(&code)).await, Ok(()));
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e3_only_the_calling_session_becomes_fresh() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let bob = person(db, "bob@example.com").await;
    let other = second_session(db, "ann@example.com").await;
    for token in [&ann.token, &other, &bob.token] {
        age(db, token).await;
    }
    assert_eq!(run(db, &ann, PASSWORD, None).await, Ok(()));
    assert!(fresh(db, &ann.token).await);
    assert!(!fresh(db, &other).await);
    assert!(!fresh(db, &bob.token).await);
    let foreign = Person {
        user: ann.user,
        token: bob.token.clone(),
    };
    assert_eq!(
        run(db, &foreign, PASSWORD, None).await,
        Err(AppError::Unauthorized)
    );
    assert!(!fresh(db, &bob.token).await);
    revoke_session(db, &other).await.unwrap();
    let gone = Person {
        user: ann.user,
        token: other,
    };
    assert_eq!(
        run(db, &gone, PASSWORD, None).await,
        Err(AppError::Unauthorized)
    );
    assert_eq!(events(db, ann.user, "reauthenticated").await, 1);
    test.drop_db().await.unwrap();
}
