#![cfg(test)]

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::LazyLock;

use argon2::password_hash::SaltString;
use argon2::{Algorithm, Argon2, Params, PasswordHasher, Version};
use auth::throttle::{email_key, ip_key};
use auth::{
    EventContext, LoginInput, LoginResult, SignupInput, SignupResult, Token, create_session,
    hash_password, resolve_session, revoke_all_for_user, revoke_session, rotate,
    set_active_organization, signup, validate_password, verify_csrf, verify_password,
};
use db::{Db, TestDb};
use kernel::{AppError, TenantId, UserId};
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";
const IP: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7));
const PERMISSION_DENIED: &str = "42501";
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

async fn update_session(db: &Db, token: &Token, set: &str) {
    let mut tx = db.system_tx().await.unwrap();
    let sql = format!("UPDATE sessions SET {set} WHERE token_hash = $1");
    let result = sqlx::query(&sql)
        .bind(token.hash().as_slice())
        .execute(tx.conn())
        .await
        .unwrap();
    assert_eq!(result.rows_affected(), 1);
    tx.commit().await.unwrap();
}

async fn login(db: &Db, email: &str, password: &str, ip: IpAddr) -> Result<LoginResult, AppError> {
    let input = LoginInput {
        email: email.to_string(),
        password: password.to_string(),
        ip,
        user_agent: None,
        device: None,
    };
    auth::login(db, input).await?.signed_in()
}

async fn attempts(db: &Db, scope: &str, key: [u8; 32]) -> i64 {
    let sql = "SELECT count(*) FROM login_attempts WHERE scope = $1 AND key_hash = $2";
    sqlx::query_scalar(sql)
        .bind(scope)
        .bind(key.as_slice())
        .fetch_one(db.pool())
        .await
        .unwrap()
}

async fn user_of(db: &Db, token: &Token) -> Option<(UserId, Option<TenantId>)> {
    resolve_session(db, token)
        .await
        .unwrap()
        .map(|info| (info.user_id, info.active_organization_id))
}

async fn insert_org(db: &Db, slug: &str) -> TenantId {
    let id: Uuid =
        sqlx::query_scalar("INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id")
            .bind(slug)
            .fetch_one(db.pool())
            .await
            .unwrap();
    TenantId::from_uuid(id)
}

async fn signed_up(db: &Db, email: &str) -> SignupResult {
    signup(db, input(email, "Acme"), &CX).await.unwrap()
}

#[tokio::test]
async fn e1_hash_then_verify() {
    let hash = hash_password(PASSWORD.into()).await.unwrap();
    assert!(
        hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"),
        "{hash}"
    );
    assert_eq!(
        verify_password(PASSWORD.into(), hash.clone()).await,
        Ok(true)
    );
    assert_eq!(
        verify_password("wrong password!".into(), hash).await,
        Ok(false)
    );
}

#[test]
fn e2_password_lengths() {
    for password in ["a".repeat(11), "a".repeat(129)] {
        let Err(AppError::Validation { fields }) = validate_password(&password) else {
            unreachable!("{} chars must be rejected", password.len());
        };
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].field, "password");
        assert_eq!(fields[0].code, "password_length");
    }
    let multi_byte = "ü".repeat(12);
    assert_eq!(multi_byte.len(), 24);
    assert_eq!(validate_password(&multi_byte), Ok(()));
}

#[test]
fn e3_token_encoding() {
    let token = Token::generate();
    let text = token.encode();
    assert_eq!(text.len(), 43);
    assert_eq!(Token::decode(&text), Some(token.clone()));
    assert_eq!(Token::decode(&text[..42]), None);
    assert_eq!(Token::decode(&format!("{}+", &text[..42])), None);
    assert_eq!(Token::decode(""), None);
    assert!(!format!("{token:?}").contains(&text));
}

#[tokio::test]
async fn e4_signup_creates_user_org_owner_and_session() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let result = signup(db, input("  Ann@Example.COM ", " Acme "), &CX)
        .await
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
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e5_duplicate_email_and_shared_org_names() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let first = signed_up(db, "ann@example.com").await;
    let again = signup(db, input("ANN@example.com", "Other"), &CX).await;
    let Err(AppError::Conflict { code, .. }) = again else {
        unreachable!("duplicate email must conflict");
    };
    assert_eq!(code, "email_taken");
    assert_eq!(count(db, "SELECT count(*) FROM organizations").await, 1);
    let second = signed_up(db, "bob@example.com").await;
    assert_ne!(first.organization_id, second.organization_id);
    let slugs: Vec<String> =
        sqlx::query_scalar("SELECT slug::text FROM organizations ORDER BY created_at")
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
    let Err(AppError::Validation { fields }) = signup(db, bad, &CX).await else {
        unreachable!("invalid input must fail validation");
    };
    let names: Vec<&str> = fields.iter().map(|f| f.field.as_str()).collect();
    assert_eq!(names, vec!["email", "password"]);
    assert_eq!(count(db, "SELECT count(*) FROM users").await, 0);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e7_failed_logins_are_generic_and_recorded() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = signed_up(db, "ann@example.com").await;
    let cases = [
        ("ann@example.com", "wrong password!"),
        ("nobody@example.com", PASSWORD),
        ("dis@example.com", PASSWORD),
    ];
    let dis = signed_up(db, "dis@example.com").await;
    sqlx::query("UPDATE users SET disabled_at = now() WHERE id = $1")
        .bind(dis.user_id.as_uuid())
        .execute(db.pool())
        .await
        .unwrap();
    for (email, password) in cases {
        let result = login(db, email, password, IP).await;
        assert!(matches!(result, Err(AppError::Unauthorized)), "{email}");
        assert_eq!(attempts(db, "email", email_key(email)).await, 1, "{email}");
    }
    assert_eq!(attempts(db, "ip", ip_key(IP)).await, 3);
    assert_eq!(user_of(db, &dis.session.token).await, None);
    let ok = login(db, "ann@example.com", PASSWORD, IP).await.unwrap();
    assert_eq!(ok.user_id, ann.user_id);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn login_picks_the_oldest_membership() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = signed_up(db, "ann@example.com").await;
    let older = insert_org(db, "older").await;
    sqlx::query(
        "INSERT INTO memberships (organization_id, user_id, role, created_at) \
         VALUES ($1, $2, 'member', now() - interval '1 day')",
    )
    .bind(older.as_uuid())
    .bind(ann.user_id.as_uuid())
    .execute(db.pool())
    .await
    .unwrap();
    let LoginResult {
        user_id,
        active_organization_id,
        session,
        ..
    } = login(db, "ann@example.com", PASSWORD, IP).await.unwrap();
    assert_eq!(
        (user_id, active_organization_id),
        (ann.user_id, Some(older))
    );
    assert_eq!(
        user_of(db, &session.token).await,
        Some((ann.user_id, Some(older)))
    );
    sqlx::query("DELETE FROM memberships")
        .execute(db.pool())
        .await
        .unwrap();
    let alone = login(db, "ann@example.com", PASSWORD, IP).await.unwrap();
    assert_eq!(alone.active_organization_id, None);
    assert_eq!(
        user_of(db, &alone.session.token).await,
        Some((ann.user_id, None))
    );
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e9_session_lifetime_revoke_and_rotate() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = signed_up(db, "ann@example.com").await;
    let (id, org) = (ann.user_id, Some(ann.organization_id));
    let expired = create_session(db, id, org, &CX, None).await.unwrap().token;
    update_session(db, &expired, "expires_at = now() - interval '1 second'").await;
    assert_eq!(user_of(db, &expired).await, None);
    let idle = create_session(db, id, org, &CX, None).await.unwrap().token;
    update_session(db, &idle, "last_seen_at = now() - interval '8 days'").await;
    assert_eq!(user_of(db, &idle).await, None);
    let fresh =
        "SELECT last_seen_at > now() - interval '5 seconds' FROM sessions WHERE token_hash = $1";
    let live = create_session(db, id, org, &CX, None).await.unwrap().token;
    update_session(db, &live, "last_seen_at = now() - interval '6 days'").await;
    assert_eq!(user_of(db, &live).await, Some((ann.user_id, org)));
    assert!(on_session(db, &live, fresh).await);
    update_session(db, &live, "last_seen_at = now() - interval '6 minutes'").await;
    user_of(db, &live).await.unwrap();
    assert!(on_session(db, &live, fresh).await);
    update_session(db, &live, "last_seen_at = now() - interval '4 minutes'").await;
    user_of(db, &live).await.unwrap();
    assert!(!on_session(db, &live, fresh).await);
    update_session(db, &live, "csrf_hash = '\\x010203'").await;
    let broken = resolve_session(db, &live).await;
    let message = "stored csrf hash has the wrong length".to_string();
    assert_eq!(broken, Err(AppError::Internal(message)));
    revoke_session(db, &live).await.unwrap();
    assert_eq!(user_of(db, &live).await, None);
    let old = ann.session;
    let new = rotate(db, &old.token).await.unwrap();
    assert_ne!(new.token, old.token);
    assert_ne!(new.csrf, old.csrf);
    assert_eq!(user_of(db, &old.token).await, None);
    let info = resolve_session(db, &new.token).await.unwrap().unwrap();
    assert_eq!(
        (info.user_id, info.active_organization_id),
        (ann.user_id, org)
    );
    assert_eq!(info.csrf_hash, new.csrf.hash());
    assert_eq!(
        rotate(db, &old.token).await.err(),
        Some(AppError::Unauthorized)
    );
    assert_eq!(
        rotate(db, &expired).await.err(),
        Some(AppError::Unauthorized)
    );
    assert_eq!(rotate(db, &idle).await.err(), Some(AppError::Unauthorized));
    let bob = signed_up(db, "bob@example.com").await;
    let second = create_session(db, id, None, &CX, None).await.unwrap().token;
    assert_eq!(user_of(db, &second).await, Some((ann.user_id, None)));
    revoke_all_for_user(db, ann.user_id).await.unwrap();
    assert_eq!(user_of(db, &new.token).await, None);
    assert_eq!(user_of(db, &second).await, None);
    let bob_org = Some(bob.organization_id);
    assert_eq!(
        user_of(db, &bob.session.token).await,
        Some((bob.user_id, bob_org))
    );
    sqlx::query("UPDATE users SET disabled_at = now() WHERE id = $1")
        .bind(bob.user_id.as_uuid())
        .execute(db.pool())
        .await
        .unwrap();
    assert_eq!(user_of(db, &bob.session.token).await, None);
    assert_eq!(
        rotate(db, &bob.session.token).await.err(),
        Some(AppError::Unauthorized)
    );
    test.drop_db().await.unwrap();
}

async fn tenant_select_fails(db: &Db, tenant: TenantId, table: &str) -> bool {
    let mut tx = db.tenant_tx(tenant).await.unwrap();
    let result = sqlx::query(&format!("SELECT * FROM {table}"))
        .fetch_all(tx.conn())
        .await;
    match result {
        Err(sqlx::Error::Database(error)) => error.code().as_deref() == Some(PERMISSION_DENIED),
        _ => false,
    }
}

#[tokio::test]
async fn e10_tenancy_and_csrf() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = signed_up(db, "ann@example.com").await;
    let token = &ann.session.token;
    let foreign = insert_org(db, "foreign").await;
    let denied = set_active_organization(db, token, foreign).await;
    assert_eq!(denied, Err(AppError::Forbidden));
    assert_eq!(
        user_of(db, token).await,
        Some((ann.user_id, Some(ann.organization_id)))
    );
    let second = insert_org(db, "second").await;
    sqlx::query(
        "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, 'member')",
    )
    .bind(second.as_uuid())
    .bind(ann.user_id.as_uuid())
    .execute(db.pool())
    .await
    .unwrap();
    set_active_organization(db, token, second).await.unwrap();
    assert_eq!(user_of(db, token).await, Some((ann.user_id, Some(second))));
    let unknown = set_active_organization(db, &Token::generate(), second).await;
    assert_eq!(unknown, Err(AppError::Forbidden));
    for table in ["sessions", "user_credentials", "login_attempts"] {
        assert!(
            tenant_select_fails(db, ann.organization_id, table).await,
            "{table}"
        );
    }
    let info = resolve_session(db, token).await.unwrap().unwrap();
    assert!(verify_csrf(&info, &ann.session.csrf.encode()));
    assert!(!verify_csrf(&info, &token.encode()));
    assert!(!verify_csrf(&info, "garbage"));
    test.drop_db().await.unwrap();
}

async fn text(db: &Db, sql: &str) -> String {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

#[tokio::test]
async fn weaker_hashes_are_upgraded_once() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    signed_up(db, "ann@example.com").await;
    let salt = SaltString::encode_b64(b"fictional-salt").unwrap();
    let params = Params::new(8192, 1, 1, None).unwrap();
    let weak = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let weak = weak.hash_password(PASSWORD.as_bytes(), &salt).unwrap();
    let sql = format!("UPDATE user_credentials SET password_hash = '{weak}'");
    sqlx::query(&sql).execute(db.pool()).await.unwrap();
    let stored = "SELECT password_hash FROM user_credentials";
    let rehashed = "SELECT count(*) FROM auth_events WHERE kind = 'password_rehashed'";
    login(db, "ann@example.com", PASSWORD, IP).await.unwrap();
    let upgraded = text(db, stored).await;
    assert!(upgraded.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
    let verified = verify_password(PASSWORD.into(), upgraded.clone()).await;
    assert_eq!((verified, count(db, rehashed).await), (Ok(true), 1));
    login(db, "ann@example.com", PASSWORD, IP).await.unwrap();
    let again = text(db, stored).await;
    assert_eq!((again, count(db, rehashed).await), (upgraded, 1));
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn login_outcomes_are_events() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = signed_up(db, "ann@example.com").await.user_id;
    let wrong = login(db, "ann@example.com", "wrong password!", IP).await;
    let unknown = login(db, "nobody@example.com", PASSWORD, IP).await;
    let unauthorized = Some(AppError::Unauthorized);
    assert_eq!(
        (wrong.err(), unknown.err()),
        (unauthorized.clone(), unauthorized)
    );
    let input = LoginInput {
        email: "ANN@example.com".into(),
        password: PASSWORD.into(),
        ip: IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 7)),
        user_agent: Some(format!("Fictional/1.0 {}", "é".repeat(300))),
        device: login(db, "ann@example.com", PASSWORD, IP)
            .await
            .unwrap()
            .device,
    };
    let outcome = auth::login(db, input).await.unwrap().signed_in();
    assert!(outcome.unwrap().device.is_none());
    let sql = format!(
        "SELECT string_agg(kind || ' ' || coalesce((user_id = '{ann}')::text, '-') \
         || ' ' || device || ' ' || host(ip) || ' ' || coalesce(char_length(user_agent), 0), \
         ', ' ORDER BY id) FROM auth_events"
    );
    let expected = "login_failed true false 192.0.2.7 0, login_failed - false 192.0.2.7 0, \
        device_trusted true false 192.0.2.7 0, login_succeeded true false 192.0.2.7 0, \
        login_succeeded true true 2001:db8::7 200";
    assert_eq!(text(db, &sql).await, expected);
    test.drop_db().await.unwrap();
}
