#![cfg(test)]

use std::net::IpAddr;

use auth::throttle::{
    device_key, email_ip_key, email_key, ip_key, release, release_in, reserve, reserve_in,
    take_slot,
};
use auth::{
    LoginInput, LoginPath, LoginResult, PasswordPolicy, SignupInput, Token, check_login_allowed,
    prune, record_failure, signup,
};
use db::{Db, TestDb};
use kernel::AppError;

const PASSWORD: &str = "correct horse battery";
const WRONG: &str = "wrong password!";
const OWNER: &str = "owner@example.com";

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

async fn owner(db: &Db) {
    let input = SignupInput {
        email: OWNER.into(),
        password: PASSWORD.into(),
        display_name: "Olive Owner".into(),
        organization_name: "Fictional Works".into(),
    };
    let context = auth::EventContext::new(ip("192.0.2.3"), None, false);
    signup(db, &PasswordPolicy::default(), None, input, &context)
        .await
        .unwrap()
        .signed_in()
        .unwrap();
}

async fn login(
    db: &Db,
    password: &str,
    from: &str,
    device: Option<&Token>,
) -> Result<LoginResult, AppError> {
    let input = LoginInput {
        email: OWNER.into(),
        password: password.into(),
        ip: ip(from),
        user_agent: None,
        device: device.cloned(),
    };
    auth::login(db, None, input).await?.signed_in()
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

async fn rows(db: &Db, scope: &str, key: [u8; 32]) -> i64 {
    let sql = "SELECT count(*) FROM login_attempts WHERE scope = $1 AND key_hash = $2";
    let query = sqlx::query_scalar(sql).bind(scope).bind(key.to_vec());
    query.fetch_one(db.pool()).await.unwrap()
}

async fn execute(db: &Db, sql: &str) {
    sqlx::query(sql).execute(db.pool()).await.unwrap();
}

fn open<'a>(email: &'a str, from: &str) -> LoginPath<'a> {
    LoginPath::Open {
        email,
        ip: ip(from),
    }
}

async fn trusted_device(db: &Db, from: &str) -> Token {
    login(db, PASSWORD, from, None)
        .await
        .unwrap()
        .device
        .unwrap()
}

const THROTTLED: &str = "SELECT count(*) FROM auth_events WHERE kind = 'login_throttled'";

#[tokio::test]
async fn the_email_ip_pair_allows_five_failures() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    owner(db).await;
    for _ in 0..5 {
        let failed = login(db, WRONG, "192.0.2.1", None).await;
        assert_eq!(failed.err(), Some(AppError::Unauthorized));
    }
    assert_eq!(
        rows(db, "email_ip", email_ip_key(OWNER, ip("192.0.2.1"))).await,
        5
    );
    assert_eq!(rows(db, "ip", ip_key(ip("192.0.2.1"))).await, 5);
    assert_eq!(rows(db, "email", email_key(OWNER)).await, 5);
    let blocked = login(db, PASSWORD, "192.0.2.1", None).await;
    assert_eq!(blocked.err(), Some(AppError::RateLimited));
    assert_eq!(count(db, THROTTLED).await, 1);
    login(db, PASSWORD, "192.0.2.2", None).await.unwrap();
    assert_eq!(
        rows(db, "email_ip", email_ip_key(OWNER, ip("192.0.2.2"))).await,
        0
    );
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn success_clears_only_its_own_pair() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    owner(db).await;
    for from in ["192.0.2.1", "192.0.2.1", "192.0.2.2"] {
        assert!(login(db, WRONG, from, None).await.is_err());
    }
    login(db, PASSWORD, "192.0.2.1", None).await.unwrap();
    assert_eq!(
        rows(db, "email_ip", email_ip_key(OWNER, ip("192.0.2.1"))).await,
        0
    );
    assert_eq!(
        rows(db, "email_ip", email_ip_key(OWNER, ip("192.0.2.2"))).await,
        1
    );
    assert_eq!(rows(db, "ip", ip_key(ip("192.0.2.1"))).await, 2);
    assert_eq!(rows(db, "email", email_key(OWNER)).await, 3);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn one_ip_allows_fifty_failures_across_emails() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    for n in 0..49 {
        let email = format!("user{n}@example.com");
        record_failure(db, open(&email, "192.0.2.9")).await.unwrap();
    }
    let fresh = open("new@example.com", "192.0.2.9");
    check_login_allowed(db, fresh).await.unwrap();
    record_failure(db, open("last@example.com", "192.0.2.9"))
        .await
        .unwrap();
    assert_eq!(
        check_login_allowed(db, fresh).await,
        Err(AppError::RateLimited)
    );
    let elsewhere = open("new@example.com", "192.0.2.10");
    check_login_allowed(db, elsewhere).await.unwrap();
    assert_eq!(count(db, "SELECT count(*) FROM login_attempts").await, 150);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e1_a_stranger_cannot_lock_out_the_owner() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    owner(db).await;
    let device = trusted_device(db, "203.0.113.5").await;
    let (mut unauthorized, mut limited) = (0, 0);
    for _ in 0..200 {
        match login(db, WRONG, "198.51.100.66", None).await.err() {
            Some(AppError::Unauthorized) => unauthorized += 1,
            Some(AppError::RateLimited) => limited += 1,
            other => panic!("expected Unauthorized or RateLimited, got {other:?}"),
        }
    }
    assert_eq!((unauthorized, limited), (5, 195));
    for n in 0..95 {
        let from = format!("192.0.2.{n}");
        record_failure(db, open(OWNER, &from)).await.unwrap();
    }
    assert_eq!(rows(db, "email", email_key(OWNER)).await, 100);
    let without = login(db, PASSWORD, "203.0.113.5", None).await;
    assert_eq!(without.err(), Some(AppError::RateLimited));
    let with = login(db, PASSWORD, "203.0.113.5", Some(&device))
        .await
        .unwrap();
    assert!(with.device.is_none());
    assert_eq!(count(db, THROTTLED).await, 196);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_distributed_guessing_hits_the_email_limit() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    owner(db).await;
    for n in 1..100 {
        let from = format!("198.51.100.{n}");
        record_failure(db, open(OWNER, &from)).await.unwrap();
    }
    let last = login(db, WRONG, "203.0.113.100", None).await;
    assert_eq!(last.err(), Some(AppError::Unauthorized));
    assert_eq!(rows(db, "email", email_key(OWNER)).await, 100);
    let fresh = login(db, PASSWORD, "203.0.113.101", None).await;
    assert_eq!(fresh.err(), Some(AppError::RateLimited));
    let other = open("other@example.com", "203.0.113.101");
    check_login_allowed(db, other).await.unwrap();
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e3_device_guessing_blocks_only_that_device() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    owner(db).await;
    let device = trusted_device(db, "192.0.2.1").await;
    let spare = trusted_device(db, "192.0.2.1").await;
    for _ in 0..10 {
        let failed = login(db, WRONG, "198.51.100.1", Some(&device)).await;
        assert_eq!(failed.err(), Some(AppError::Unauthorized));
    }
    assert_eq!(rows(db, "device", device_key(&device)).await, 10);
    assert_eq!(rows(db, "email", email_key(OWNER)).await, 0);
    assert_eq!(rows(db, "ip", ip_key(ip("198.51.100.1"))).await, 0);
    let blocked = login(db, PASSWORD, "198.51.100.1", Some(&device)).await;
    assert_eq!(blocked.err(), Some(AppError::RateLimited));
    let event = "SELECT count(*) FROM auth_events \
                 WHERE kind = 'login_throttled' AND device AND user_id IS NOT NULL";
    assert_eq!(count(db, event).await, 1);
    login(db, PASSWORD, "198.51.100.1", Some(&spare))
        .await
        .unwrap();
    login(db, PASSWORD, "203.0.113.20", None).await.unwrap();
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn a_device_success_clears_its_failures() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    owner(db).await;
    let device = trusted_device(db, "192.0.2.1").await;
    for _ in 0..9 {
        assert!(login(db, WRONG, "192.0.2.1", Some(&device)).await.is_err());
    }
    login(db, PASSWORD, "192.0.2.1", Some(&device))
        .await
        .unwrap();
    assert_eq!(rows(db, "device", device_key(&device)).await, 0);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn a_blocked_request_never_verifies_the_password() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    owner(db).await;
    for _ in 0..5 {
        record_failure(db, open(OWNER, "192.0.2.1")).await.unwrap();
    }
    execute(
        db,
        "UPDATE user_credentials SET password_hash = 'not-a-hash'",
    )
    .await;
    let blocked = login(db, PASSWORD, "192.0.2.1", None).await;
    assert_eq!(blocked.err(), Some(AppError::RateLimited));
    let open_door = login(db, PASSWORD, "192.0.2.2", None).await;
    assert!(matches!(open_door, Err(AppError::Internal(_))));
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn legacy_and_expired_rows_are_ignored_and_pruned() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    owner(db).await;
    for _ in 0..5 {
        record_failure(db, open(OWNER, "192.0.2.1")).await.unwrap();
    }
    let key = email_key(OWNER).to_vec();
    let sql = "INSERT INTO login_attempts (key_hash) SELECT $1 FROM generate_series(1, 200)";
    sqlx::query(sql).bind(key).execute(db.pool()).await.unwrap();
    assert_eq!(count(db, "SELECT count(*) FROM login_attempts").await, 216);
    check_login_allowed(db, open(OWNER, "192.0.2.2"))
        .await
        .unwrap();
    let path = open(OWNER, "192.0.2.1");
    assert_eq!(
        check_login_allowed(db, path).await,
        Err(AppError::RateLimited)
    );
    execute(
        db,
        "UPDATE login_attempts SET attempted_at = now() - interval '14 minutes'",
    )
    .await;
    assert_eq!(
        check_login_allowed(db, path).await,
        Err(AppError::RateLimited)
    );
    prune(db).await.unwrap();
    assert_eq!(count(db, "SELECT count(*) FROM login_attempts").await, 16);
    execute(
        db,
        "UPDATE login_attempts SET attempted_at = now() - interval '15 minutes'",
    )
    .await;
    check_login_allowed(db, path).await.unwrap();
    prune(db).await.unwrap();
    assert_eq!(count(db, "SELECT count(*) FROM login_attempts").await, 1);
    sqlx::query(sql)
        .bind(email_key(OWNER).to_vec())
        .execute(db.pool())
        .await
        .unwrap();
    record_failure(db, path).await.unwrap();
    assert_eq!(count(db, "SELECT count(*) FROM login_attempts").await, 4);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r2_each_scope_is_pruned_after_its_own_window() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let from = ip("192.0.2.40");
    for path in [
        LoginPath::OauthRegister(from),
        LoginPath::OauthToken(from),
        open(OWNER, "192.0.2.40"),
    ] {
        record_failure(db, path).await.unwrap();
    }
    let stamp = |scope: &str, age: &str| {
        format!(
            "UPDATE login_attempts SET attempted_at = now() - interval '{age}' \
             WHERE scope = '{scope}'"
        )
    };
    execute(db, &stamp("oauth_register", "59 minutes")).await;
    execute(db, &stamp("oauth_token", "59 seconds")).await;
    execute(db, &stamp("email_ip", "14 minutes")).await;
    prune(db).await.unwrap();
    let all = "SELECT count(*) FROM login_attempts";
    assert_eq!(count(db, all).await, 5);
    execute(db, &stamp("oauth_register", "60 minutes")).await;
    execute(db, &stamp("oauth_token", "60 seconds")).await;
    execute(db, &stamp("email_ip", "15 minutes")).await;
    prune(db).await.unwrap();
    let left = "SELECT string_agg(scope, ',' ORDER BY scope) FROM login_attempts";
    let scopes: String = sqlx::query_scalar(left).fetch_one(db.pool()).await.unwrap();
    assert_eq!(scopes, "email,ip");
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r1_a_reservation_counts_until_it_is_released() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let path = LoginPath::Reset {
        email: OWNER,
        ip: ip("192.0.2.60"),
    };
    let first = reserve(db, path).await.unwrap();
    assert_eq!(first.ids().len(), 2);
    let all = "SELECT count(*) FROM login_attempts";
    assert_eq!(count(db, all).await, 2);
    for _ in 0..4 {
        take_slot(db, path).await.unwrap();
    }
    assert_eq!(reserve(db, path).await, Err(AppError::RateLimited));
    assert_eq!(take_slot(db, path).await, Err(AppError::RateLimited));
    assert_eq!(count(db, all).await, 10);
    release(db, &first).await.unwrap();
    assert_eq!(count(db, all).await, 8);
    let mut tx = db.system_tx().await.unwrap();
    let again = reserve_in(tx.conn(), path).await.unwrap().unwrap();
    assert_eq!(reserve_in(tx.conn(), path).await.unwrap(), None);
    release_in(tx.conn(), &again).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(count(db, all).await, 8);
    test.drop_db().await.unwrap();
}
