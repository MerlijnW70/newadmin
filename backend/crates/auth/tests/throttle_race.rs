#![cfg(test)]

use std::net::IpAddr;
use std::time::Duration;

use auth::throttle::{email_ip_key, email_key, ip_key, lock_ids};
use auth::{LoginInput, LoginPath, PasswordPolicy, SignupInput, signup};
use db::testing::{admin_url, with_database};
use db::{Db, TestDb};
use kernel::AppError;

const PASSWORD: &str = "correct horse battery";
const WRONG: &str = "wrong password!";
const OWNER: &str = "owner@example.com";
const FROM: &str = "203.0.113.70";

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
        .unwrap();
}

async fn login(db: &Db, password: &str) -> Result<(), AppError> {
    let input = LoginInput {
        email: OWNER.into(),
        password: password.into(),
        ip: ip(FROM),
        user_agent: None,
        device: None,
    };
    auth::login(db, None, input).await?.signed_in().map(drop)
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

async fn rows(db: &Db, scope: &str, key: [u8; 32]) -> i64 {
    let sql = "SELECT count(*) FROM login_attempts WHERE scope = $1 AND key_hash = $2";
    let query = sqlx::query_scalar(sql).bind(scope).bind(key.to_vec());
    query.fetch_one(db.pool()).await.unwrap()
}

async fn wide(db: &Db, size: u32) -> Db {
    let sql = "SELECT current_database()::text";
    let name: String = sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap();
    Db::connect(&with_database(&admin_url(), &name), size)
        .await
        .unwrap()
}

async fn wait_for_lock_waiters(db: &Db, expected: i64) {
    let sql = "SELECT count(*) FROM pg_stat_activity \
               WHERE datname = current_database() AND wait_event_type = 'Lock'";
    while count(db, sql).await < expected {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn e1_a_burst_of_twenty_wrong_passwords_reaches_verification_five_times() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    owner(db).await;
    let pool = wide(db, 24).await;
    let mut holder = pool.system_tx().await.unwrap();
    let path = LoginPath::Open {
        email: OWNER,
        ip: ip(FROM),
    };
    for id in lock_ids(path) {
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(id)
            .execute(holder.conn())
            .await
            .unwrap();
    }
    let attempts: Vec<_> = (0..20)
        .map(|_| {
            let pool = pool.clone();
            tokio::spawn(async move { login(&pool, WRONG).await })
        })
        .collect();
    wait_for_lock_waiters(db, 20).await;
    let held = "SELECT count(*) FROM login_attempts WHERE scope <> 'signup'";
    assert_eq!(count(db, held).await, 0);
    holder.commit().await.unwrap();
    let mut outcomes = Vec::new();
    for attempt in attempts {
        outcomes.push(attempt.await.unwrap().unwrap_err());
    }
    let refused = outcomes
        .iter()
        .filter(|error| **error == AppError::RateLimited)
        .count();
    let failed = outcomes
        .iter()
        .filter(|error| **error == AppError::Unauthorized)
        .count();
    assert_eq!((failed, refused), (5, 15));
    let events = "SELECT count(*) FROM auth_events WHERE kind = 'login_failed'";
    assert_eq!(count(db, events).await, 5);
    let throttled = "SELECT count(*) FROM auth_events WHERE kind = 'login_throttled'";
    assert_eq!(count(db, throttled).await, 15);
    assert_eq!(rows(db, "email_ip", email_ip_key(OWNER, ip(FROM))).await, 5);
    assert_eq!(rows(db, "ip", ip_key(ip(FROM))).await, 5);
    assert_eq!(rows(db, "email", email_key(OWNER)).await, 5);
    pool.pool().close().await;
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_a_success_frees_the_budget_of_the_pair() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    owner(db).await;
    for _ in 0..4 {
        assert_eq!(login(db, WRONG).await, Err(AppError::Unauthorized));
    }
    login(db, PASSWORD).await.unwrap();
    assert_eq!(rows(db, "email_ip", email_ip_key(OWNER, ip(FROM))).await, 0);
    assert_eq!(rows(db, "ip", ip_key(ip(FROM))).await, 4);
    assert_eq!(rows(db, "email", email_key(OWNER)).await, 4);
    for _ in 0..5 {
        assert_eq!(login(db, WRONG).await, Err(AppError::Unauthorized));
    }
    assert_eq!(login(db, WRONG).await, Err(AppError::RateLimited));
    assert_eq!(rows(db, "email_ip", email_ip_key(OWNER, ip(FROM))).await, 5);
    assert_eq!(rows(db, "ip", ip_key(ip(FROM))).await, 9);
    assert_eq!(rows(db, "email", email_key(OWNER)).await, 9);
    let events = "SELECT count(*) FROM auth_events WHERE kind = 'login_failed'";
    assert_eq!(count(db, events).await, 9);
    test.drop_db().await.unwrap();
}
