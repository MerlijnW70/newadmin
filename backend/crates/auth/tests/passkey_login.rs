#![cfg(test)]

use std::net::IpAddr;

use auth::codes::{CEREMONY_INVALID, PASSKEYS_UNAVAILABLE};
use auth::testing::{TEST_ORIGIN, TestPasskey};
use auth::throttle::passkey_key;
use auth::{
    EventContext, LoginInput, LoginOutcome, LoginResult, MAX_PASSKEY, NewPasskey, PasskeyContext,
    PasswordPolicy, SignupInput, Token, finish_login, finish_registration, instant_of, login,
    remove_passkey, resolve_session, signup, start_login, start_registration,
};
use config::WebauthnSettings;
use db::{Db, TestDb};
use kernel::{AppError, UserId};
use serde_json::json;
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";

fn soft() -> TestPasskey {
    TestPasskey::new().unwrap()
}

fn settings() -> Option<WebauthnSettings> {
    Some(WebauthnSettings::parse(TEST_ORIGIN, None, "Ledger Lane").unwrap())
}

fn ip() -> IpAddr {
    "198.51.100.70".parse().unwrap()
}

fn ctx() -> EventContext {
    EventContext::new(ip(), Some("Phone/9.0"), false)
}

fn input(device: Option<&Token>) -> PasskeyContext<'_> {
    PasskeyContext {
        ip: ip(),
        user_agent: Some("Phone/9.0"),
        device,
    }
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

async fn enroll(db: &Db, key: &mut TestPasskey, user: UserId) -> Uuid {
    let (ceremony, options) = start_registration(db, settings().as_ref(), user)
        .await
        .unwrap();
    let credential = key.register(&options).unwrap();
    let new = NewPasskey {
        ceremony: &ceremony,
        credential: &credential,
        name: "Phone",
    };
    let view = finish_registration(db, settings().as_ref(), user, new, &ctx()).await;
    view.unwrap().id
}

async fn passkey_sign_in(db: &Db, key: &mut TestPasskey) -> Result<LoginResult, AppError> {
    let (ceremony, options) = start_login(db, settings().as_ref(), ip()).await.unwrap();
    let credential = key.sign(&options).unwrap();
    finish_login(
        db,
        settings().as_ref(),
        None,
        &ceremony,
        &credential,
        &input(None),
    )
    .await
}

async fn password(db: &Db, email: &str) -> LoginOutcome {
    let input = LoginInput {
        email: email.into(),
        password: PASSWORD.into(),
        ip: ip(),
        user_agent: None,
        device: None,
    };
    login(db, None, input).await.unwrap()
}

async fn events(db: &Db) -> Vec<(String, Option<Uuid>)> {
    sqlx::query_as(
        "SELECT kind, user_id FROM auth_events \
         WHERE kind NOT IN ('passkey_registered', 'device_trusted') ORDER BY id",
    )
    .fetch_all(db.pool())
    .await
    .unwrap()
}

async fn clear_events(db: &Db) {
    sqlx::query("DELETE FROM auth_events")
        .execute(db.pool())
        .await
        .unwrap();
}

async fn failures(db: &Db, scope: &str, key: [u8; 32]) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM login_attempts WHERE scope = $1 AND key_hash = $2")
        .bind(scope)
        .bind(key.as_slice())
        .fetch_one(db.pool())
        .await
        .unwrap()
}

fn ceremony_invalid() -> AppError {
    AppError::BadRequest {
        code: CEREMONY_INVALID,
        message: "The passkey request has expired or was already used".into(),
    }
}

fn kind(name: &str, user: UserId) -> (String, Option<Uuid>) {
    (name.into(), Some(user.as_uuid()))
}

#[tokio::test]
async fn e1_a_passkey_sign_in_skips_totp_and_is_fresh() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    sqlx::query(
        "INSERT INTO user_totp (user_id, secret_sealed, confirmed_at) VALUES ($1, '\\x00', now())",
    )
    .bind(ann.as_uuid())
    .execute(db.pool())
    .await
    .unwrap();
    let mut key = soft();
    enroll(db, &mut key, ann).await;
    let outcome = password(db, "ann@example.com").await;
    assert!(matches!(outcome, LoginOutcome::MfaRequired { .. }));
    clear_events(db).await;
    let (ceremony, options) = start_login(db, settings().as_ref(), ip()).await.unwrap();
    let wire = serde_json::to_value(&options).unwrap();
    assert_eq!(wire["publicKey"]["userVerification"], "required");
    assert_eq!(wire["publicKey"]["rpId"], "app.example.com");
    assert_eq!(wire["publicKey"]["allowCredentials"], json!([]));
    let credential = key.sign(&options).unwrap();
    let result = finish_login(
        db,
        settings().as_ref(),
        None,
        &ceremony,
        &credential,
        &input(None),
    )
    .await
    .unwrap();
    assert_eq!(result.user_id, ann);
    assert!(result.active_organization_id.is_some());
    let device = result.device.unwrap();
    let info = resolve_session(db, &result.session.token)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(info.user_id, ann);
    assert!(info.fresh);
    let created: i64 = sqlx::query_scalar(
        "SELECT (extract(epoch FROM created_at) * 1000000)::bigint \
         FROM sessions WHERE token_hash = $1",
    )
    .bind(result.session.token.hash().as_slice())
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(info.authenticated_at, instant_of(created).unwrap());
    let meta: (Option<String>, Option<String>, Vec<u8>) = sqlx::query_as(
        "SELECT host(ip), user_agent, device_hash FROM sessions WHERE token_hash = $1",
    )
    .bind(result.session.token.hash().as_slice())
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(
        meta,
        (
            Some("198.51.100.70".into()),
            Some("Phone/9.0".into()),
            device.hash().to_vec()
        )
    );
    assert_eq!(
        events(db).await,
        [
            kind("passkey_login_succeeded", ann),
            kind("login_succeeded", ann)
        ]
    );
    let (ceremony, options) = start_login(db, settings().as_ref(), ip()).await.unwrap();
    let credential = key.sign(&options).unwrap();
    let again = finish_login(
        db,
        settings().as_ref(),
        None,
        &ceremony,
        &credential,
        &input(Some(&device)),
    )
    .await
    .unwrap();
    assert!(again.device.is_none());
    let trusted: bool = sqlx::query_scalar(
        "SELECT device FROM auth_events WHERE kind = 'passkey_login_succeeded' ORDER BY id DESC",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert!(trusted);
    let (ceremony, options) = start_login(db, settings().as_ref(), ip()).await.unwrap();
    let credential = key.sign(&options).unwrap();
    let stranger = Token::generate();
    let fresh = finish_login(
        db,
        settings().as_ref(),
        None,
        &ceremony,
        &credential,
        &input(Some(&stranger)),
    )
    .await
    .unwrap();
    assert!(fresh.device.is_some());
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_ceremonies_are_single_use_and_bound_to_their_challenge() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let mut key = soft();
    enroll(db, &mut key, ann).await;
    let (ceremony, options) = start_login(db, settings().as_ref(), ip()).await.unwrap();
    let credential = key.sign(&options).unwrap();
    let s = settings();
    finish_login(db, s.as_ref(), None, &ceremony, &credential, &input(None))
        .await
        .unwrap();
    let replay = finish_login(db, s.as_ref(), None, &ceremony, &credential, &input(None)).await;
    assert_eq!(replay.map(|_| ()), Err(ceremony_invalid()));
    clear_events(db).await;
    let (other, _) = start_login(db, s.as_ref(), ip()).await.unwrap();
    let crossed = finish_login(db, s.as_ref(), None, &other, &credential, &input(None)).await;
    assert_eq!(crossed.map(|_| ()), Err(AppError::Unauthorized));
    assert_eq!(events(db).await, [kind("passkey_login_failed", ann)]);
    assert_eq!(failures(db, "passkey", passkey_key(ip())).await, 1);
    let (ceremony, _) = start_login(db, s.as_ref(), ip()).await.unwrap();
    let garbage = finish_login(db, s.as_ref(), None, &ceremony, &json!({}), &input(None)).await;
    assert_eq!(garbage.map(|_| ()), Err(AppError::Unauthorized));
    let anonymous: Option<Uuid> =
        sqlx::query_scalar("SELECT user_id FROM auth_events ORDER BY id DESC LIMIT 1")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(anonymous, None);
    let (ceremony, options) = start_login(db, s.as_ref(), ip()).await.unwrap();
    key.use_origin("https://evil.example.net").unwrap();
    let evil = key.sign(&options).unwrap();
    let refused = finish_login(db, s.as_ref(), None, &ceremony, &evil, &input(None)).await;
    assert_eq!(refused.map(|_| ()), Err(AppError::Unauthorized));
    assert_eq!(failures(db, "passkey", passkey_key(ip())).await, 3);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e4_a_removed_passkey_no_longer_signs_in_but_the_password_does() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let mut key = soft();
    let id = enroll(db, &mut key, ann).await;
    remove_passkey(db, ann, id, &ctx()).await.unwrap();
    clear_events(db).await;
    let result = passkey_sign_in(db, &mut key).await;
    assert_eq!(result.map(|_| ()), Err(AppError::Unauthorized));
    assert_eq!(
        events(db).await,
        [("passkey_login_failed".to_string(), None)]
    );
    assert!(matches!(
        password(db, "ann@example.com").await,
        LoginOutcome::SignedIn(_)
    ));
    test.drop_db().await.unwrap();
}

async fn sign_count(db: &Db, id: Uuid) -> (i64, bool) {
    sqlx::query_as(
        "SELECT (passkey #>> '{cred,counter}')::bigint, \
         coalesce(last_used_at > now() - interval '1 minute', false) FROM passkeys WHERE id = $1",
    )
    .bind(id)
    .fetch_one(db.pool())
    .await
    .unwrap()
}

#[tokio::test]
async fn r5_the_counter_and_last_use_are_updated() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let mut key = soft();
    let id = enroll(db, &mut key, ann).await;
    let (registered, _) = sign_count(db, id).await;
    let used: Option<String> = sqlx::query_scalar("SELECT last_used_at::text FROM passkeys")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(used, None);
    passkey_sign_in(db, &mut key).await.unwrap();
    let (first, used) = sign_count(db, id).await;
    assert!(first > registered);
    assert!(used);
    passkey_sign_in(db, &mut key).await.unwrap();
    assert!(sign_count(db, id).await.0 > first);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5_a_disabled_user_cannot_sign_in() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let mut key = soft();
    enroll(db, &mut key, ann).await;
    sqlx::query("UPDATE users SET disabled_at = now()")
        .execute(db.pool())
        .await
        .unwrap();
    clear_events(db).await;
    let result = passkey_sign_in(db, &mut key).await;
    assert_eq!(result.map(|_| ()), Err(AppError::Unauthorized));
    assert_eq!(events(db).await, [kind("passkey_login_failed", ann)]);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5_twenty_failures_per_ip_block_the_start() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    assert_eq!(MAX_PASSKEY, 20);
    for _ in 0..19 {
        sqlx::query("INSERT INTO login_attempts (scope, key_hash) VALUES ('passkey', $1)")
            .bind(passkey_key(ip()).as_slice())
            .execute(db.pool())
            .await
            .unwrap();
    }
    start_login(db, settings().as_ref(), ip()).await.unwrap();
    let (ceremony, _) = start_login(db, settings().as_ref(), ip()).await.unwrap();
    let failed = finish_login(
        db,
        settings().as_ref(),
        None,
        &ceremony,
        &json!({}),
        &input(None),
    )
    .await;
    assert_eq!(failed.map(|_| ()), Err(AppError::Unauthorized));
    let blocked = start_login(db, settings().as_ref(), ip()).await;
    assert_eq!(blocked.map(|_| ()), Err(AppError::RateLimited));
    let elsewhere = start_login(db, settings().as_ref(), "192.0.2.80".parse().unwrap()).await;
    assert!(elsewhere.is_ok());
    let unavailable = AppError::ServiceUnavailable {
        code: PASSKEYS_UNAVAILABLE,
    };
    assert_eq!(
        start_login(db, None, ip()).await.map(|_| ()),
        Err(unavailable.clone())
    );
    let none = finish_login(db, None, None, &ceremony, &json!({}), &input(None)).await;
    assert_eq!(none.map(|_| ()), Err(unavailable));
    test.drop_db().await.unwrap();
}
