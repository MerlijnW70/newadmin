#![cfg(test)]

use std::net::IpAddr;

use auth::mfa::current_step;
use auth::testing::{TEST_ORIGIN, TestPasskey, mark_verified};
use auth::totp::{base32_decode, format_code, totp};
use auth::{
    EventContext, LoginInput, LoginOutcome, LoginResult, MailSetup, NewPasskey, PasskeyContext,
    PasswordPolicy, SignupInput, Token, confirm_reset, confirm_totp, deliver_due, finish_login,
    finish_registration, login, request_reset, signup, start_login, start_registration, start_totp,
};
use config::{DataKey, WebauthnSettings};
use db::{Db, TestDb};
use kernel::{AppError, UserId};
use mail_transport::{Mailbox, MemoryMailer};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";
const NEW_PASSWORD: &str = "violet river cobalt lantern";
const ANN: &str = "ann@example.com";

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
    "198.51.100.90".parse().unwrap()
}

fn ctx() -> EventContext {
    EventContext::new(ip(), Some("Laptop/1.0"), false)
}

fn settings() -> Option<WebauthnSettings> {
    Some(WebauthnSettings::parse(TEST_ORIGIN, None, "Ledger Lane").unwrap())
}

async fn person(db: &Db) -> UserId {
    let input = SignupInput {
        email: ANN.into(),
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

async fn passkey_sign_in(db: &Db, passkey: &mut TestPasskey) -> Result<LoginResult, AppError> {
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
        None,
        &ceremony,
        &credential,
        &input,
    )
    .await
}

async fn second_organization(db: &Db, user: UserId) -> Uuid {
    let sql = "WITH org AS (INSERT INTO organizations (name, slug) \
               VALUES ('Second Fictional', 'second-fictional') RETURNING id) \
               INSERT INTO memberships (organization_id, user_id, role) \
               SELECT org.id, $1, 'owner' FROM org RETURNING organization_id";
    sqlx::query_scalar(sql)
        .bind(user.as_uuid())
        .fetch_one(db.pool())
        .await
        .unwrap()
}

async fn first_organization(db: &Db, user: UserId) -> Uuid {
    let sql = "SELECT organization_id FROM memberships WHERE user_id = $1 \
               ORDER BY seq LIMIT 1";
    sqlx::query_scalar(sql)
        .bind(user.as_uuid())
        .fetch_one(db.pool())
        .await
        .unwrap()
}

async fn grant(db: &Db, tenant: Uuid, user: UserId) -> Uuid {
    let sql = "INSERT INTO agent_grants (tenant_id, user_id, kind, name, scopes, expires_at) \
               VALUES ($1, $2, 'personal', 'Fictional helper', ARRAY['tools:read'], \
               now() + interval '30 days') RETURNING id";
    sqlx::query_scalar(sql)
        .bind(tenant)
        .bind(user.as_uuid())
        .fetch_one(db.pool())
        .await
        .unwrap()
}

async fn agent_token(db: &Db, grant: Uuid) -> [u8; 32] {
    let hash = Token::generate().hash();
    let sql = "INSERT INTO agent_tokens (token_hash, grant_id, kind, expires_at) \
               VALUES ($1, $2, 'access', now() + interval '1 hour')";
    sqlx::query(sql)
        .bind(hash.as_slice())
        .bind(grant)
        .execute(db.pool())
        .await
        .unwrap();
    hash
}

async fn authenticates(db: &Db, hash: &[u8; 32]) -> bool {
    let sql = "SELECT count(*) FROM agent_tokens t JOIN agent_grants g ON g.id = t.grant_id \
               JOIN users u ON u.id = g.user_id \
               JOIN memberships m ON m.organization_id = g.tenant_id AND m.user_id = g.user_id \
               WHERE t.token_hash = $1 AND t.kind = 'access' \
                 AND t.revoked_at IS NULL AND t.expires_at > now() \
                 AND g.revoked_at IS NULL AND g.expires_at > now() AND u.disabled_at IS NULL";
    let found: i64 = sqlx::query_scalar(sql)
        .bind(hash.as_slice())
        .fetch_one(db.pool())
        .await
        .unwrap();
    found == 1
}

async fn reset_token(db: &Db) -> String {
    let key = key();
    request_reset(db, Some(setup(&key)), ANN, &ctx())
        .await
        .unwrap();
    let mailer = MemoryMailer::new();
    let from = Mailbox::address("noreply@example.com");
    deliver_due(db, &key, &mailer, &from).await.unwrap();
    let sent = mailer.sent();
    let body = &sent.last().unwrap().text_body;
    let marker = format!("{TEST_ORIGIN}/reset-password#token=");
    let start = body.find(&marker).unwrap() + marker.len();
    body.get(start..)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .to_string()
}

async fn confirm(db: &Db, token: &str) -> Result<(), AppError> {
    let key = key();
    let policy = PasswordPolicy::default();
    confirm_reset(db, &policy, Some(setup(&key)), token, NEW_PASSWORD, &ctx()).await
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

async fn events(db: &Db, kind: &str) -> i64 {
    let sql = format!("SELECT count(*) FROM auth_events WHERE kind = '{kind}'");
    count(db, &sql).await
}

async fn sign_in(db: &Db) -> LoginOutcome {
    let input = LoginInput {
        email: ANN.into(),
        password: NEW_PASSWORD.into(),
        ip: ip(),
        user_agent: None,
        device: None,
    };
    let key = key();
    login(db, Some(setup(&key)), input).await.unwrap()
}

const PASSKEYS: &str = "SELECT count(*) FROM passkeys";
const TOTP: &str = "SELECT count(*) FROM user_totp";
const RECOVERY: &str = "SELECT count(*) FROM recovery_codes";
const LIVE_GRANTS: &str = "SELECT count(*) FROM agent_grants WHERE revoked_at IS NULL";
const LIVE_TOKENS: &str = "SELECT count(*) FROM agent_tokens WHERE revoked_at IS NULL";

#[tokio::test]
async fn e5_a_reset_of_an_unverified_account_removes_what_others_added() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let user = person(db).await;
    let mut passkey = TestPasskey::new().unwrap();
    enroll(db, &mut passkey, user).await;
    enable_totp(db, user).await;
    let first = grant(db, first_organization(db, user).await, user).await;
    let second = grant(db, second_organization(db, user).await, user).await;
    let old = agent_token(db, first).await;
    let refresh = agent_token(db, first).await;
    let other = agent_token(db, second).await;
    assert!(authenticates(db, &old).await);
    assert!(count(db, RECOVERY).await > 0);
    let token = reset_token(db).await;
    confirm(db, &token).await.unwrap();
    assert_eq!(count(db, PASSKEYS).await, 0);
    assert_eq!(count(db, TOTP).await, 0);
    assert_eq!(count(db, RECOVERY).await, 0);
    assert_eq!(count(db, LIVE_GRANTS).await, 0);
    assert_eq!(count(db, LIVE_TOKENS).await, 0);
    for hash in [old, refresh, other] {
        assert!(!authenticates(db, &hash).await);
    }
    assert_eq!(
        passkey_sign_in(db, &mut passkey).await.unwrap_err(),
        AppError::Unauthorized
    );
    assert_eq!(events(db, "password_reset").await, 1);
    assert_eq!(events(db, "account_reclaimed").await, 1);
    let sql = format!(
        "SELECT count(*) FROM auth_events WHERE kind = 'account_reclaimed' \
         AND user_id = '{}' AND ip = '198.51.100.90' AND user_agent = 'Laptop/1.0'",
        user.as_uuid()
    );
    assert_eq!(count(db, &sql).await, 1);
    assert!(matches!(sign_in(db).await, LoginOutcome::SignedIn(_)));
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e6_a_verified_owner_keeps_passkeys_and_mfa_but_loses_grants() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let user = person(db).await;
    mark_verified(db, user).await.unwrap();
    let mut passkey = TestPasskey::new().unwrap();
    enroll(db, &mut passkey, user).await;
    enable_totp(db, user).await;
    let recovery = count(db, RECOVERY).await;
    let granted = grant(db, first_organization(db, user).await, user).await;
    let old = agent_token(db, granted).await;
    let token = reset_token(db).await;
    confirm(db, &token).await.unwrap();
    assert_eq!(count(db, PASSKEYS).await, 1);
    assert_eq!(count(db, TOTP).await, 1);
    assert_eq!(count(db, RECOVERY).await, recovery);
    assert_eq!(count(db, LIVE_GRANTS).await, 0);
    assert_eq!(count(db, LIVE_TOKENS).await, 0);
    assert!(!authenticates(db, &old).await);
    assert!(matches!(
        sign_in(db).await,
        LoginOutcome::MfaRequired { .. }
    ));
    assert_eq!(
        passkey_sign_in(db, &mut passkey).await.unwrap().user_id,
        user
    );
    assert_eq!(events(db, "account_reclaimed").await, 1);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_one_revoked_grant_is_enough_to_record_the_reclaim() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let user = person(db).await;
    mark_verified(db, user).await.unwrap();
    grant(db, first_organization(db, user).await, user).await;
    let token = reset_token(db).await;
    confirm(db, &token).await.unwrap();
    assert_eq!(count(db, LIVE_GRANTS).await, 0);
    assert_eq!(events(db, "account_reclaimed").await, 1);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_nothing_to_reclaim_records_only_the_reset() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let user = person(db).await;
    mark_verified(db, user).await.unwrap();
    let tenant = first_organization(db, user).await;
    let earlier = grant(db, tenant, user).await;
    let kept = agent_token(db, earlier).await;
    let sql = "UPDATE agent_grants SET revoked_at = '2026-01-02T03:04:05Z'";
    sqlx::query(sql).execute(db.pool()).await.unwrap();
    let token = reset_token(db).await;
    confirm(db, &token).await.unwrap();
    assert_eq!(events(db, "password_reset").await, 1);
    assert_eq!(events(db, "account_reclaimed").await, 0);
    let sql = "SELECT count(*) FROM agent_grants \
               WHERE revoked_at = '2026-01-02T03:04:05Z'::timestamptz";
    assert_eq!(count(db, sql).await, 1);
    assert!(!authenticates(db, &kept).await);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r3_a_reset_of_an_unverified_account_without_extras_records_no_reclaim() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    person(db).await;
    let token = reset_token(db).await;
    confirm(db, &token).await.unwrap();
    assert_eq!(events(db, "password_reset").await, 1);
    assert_eq!(events(db, "account_reclaimed").await, 0);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e7_a_failed_reset_changes_nothing() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let user = person(db).await;
    let mut passkey = TestPasskey::new().unwrap();
    enroll(db, &mut passkey, user).await;
    enable_totp(db, user).await;
    let granted = grant(db, first_organization(db, user).await, user).await;
    let old = agent_token(db, granted).await;
    let recovery = count(db, RECOVERY).await;
    for sql in [
        "CREATE FUNCTION fail_reset() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'forced reset failure'; END $$",
        "CREATE TRIGGER fail_reset BEFORE INSERT ON auth_events FOR EACH ROW \
         WHEN (NEW.kind = 'password_reset') EXECUTE FUNCTION fail_reset()",
    ] {
        sqlx::query(sql).execute(db.pool()).await.unwrap();
    }
    let token = reset_token(db).await;
    assert!(confirm(db, &token).await.is_err());
    assert_eq!(count(db, PASSKEYS).await, 1);
    assert_eq!(count(db, TOTP).await, 1);
    assert_eq!(count(db, RECOVERY).await, recovery);
    assert_eq!(count(db, LIVE_GRANTS).await, 1);
    assert_eq!(count(db, LIVE_TOKENS).await, 1);
    assert!(authenticates(db, &old).await);
    let sql = "SELECT count(*) FROM account_tokens WHERE purpose = 'password_reset' \
               AND used_at IS NULL";
    assert_eq!(count(db, sql).await, 1);
    assert_eq!(events(db, "account_reclaimed").await, 0);
    sqlx::query("DROP TRIGGER fail_reset ON auth_events")
        .execute(db.pool())
        .await
        .unwrap();
    confirm(db, &token).await.unwrap();
    assert_eq!(count(db, PASSKEYS).await, 0);
    assert_eq!(events(db, "account_reclaimed").await, 1);
    test_db.drop_db().await.unwrap();
}
