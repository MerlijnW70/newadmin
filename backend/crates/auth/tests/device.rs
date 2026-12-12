#![cfg(test)]

use auth::events::{EventContext, EventKind, prune, prune_if_due, record};
use auth::{
    LoginInput, PasswordPolicy, SignupInput, SignupResult, Token, check_device, issue_device,
    owns_device, signup,
};
use db::{Db, TestDb};
use kernel::{TenantId, UserId};

const PERMISSION_DENIED: &str = "42501";

async fn person(db: &Db, email: &str) -> SignupResult {
    let input = SignupInput {
        email: email.into(),
        password: "correct horse battery".into(),
        display_name: "Robin Fictional".into(),
        organization_name: "Fictional Works".into(),
    };
    let context = EventContext::new([192, 0, 2, 3].into(), None, false);
    signup(db, &PasswordPolicy::default(), None, input, &context)
        .await
        .unwrap()
        .signed_in()
        .unwrap()
}

async fn issue(db: &Db, user: UserId) -> Token {
    let mut tx = db.system_tx().await.unwrap();
    let token = issue_device(tx.conn(), user).await.unwrap();
    tx.commit().await.unwrap();
    token
}

async fn check(db: &Db, token: &Token, email: &str) -> Option<UserId> {
    let mut tx = db.system_tx().await.unwrap();
    let user = check_device(tx.conn(), token, email).await.unwrap();
    tx.commit().await.unwrap();
    user
}

async fn owns(db: &Db, token: &Token, user: UserId) -> bool {
    let mut tx = db.system_tx().await.unwrap();
    let owned = owns_device(tx.conn(), token, user).await.unwrap();
    tx.commit().await.unwrap();
    owned
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

async fn on_device(db: &Db, token: &Token, sql: &str) -> bool {
    let query = sqlx::query_scalar(sql).bind(token.hash().to_vec());
    query.fetch_one(db.pool()).await.unwrap()
}

async fn execute(db: &Db, sql: &str) {
    sqlx::query(sql).execute(db.pool()).await.unwrap();
}

#[tokio::test]
async fn an_issued_device_is_hashed_and_lasts_a_year() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let token = issue(db, ann.user_id).await;
    let year = "SELECT expires_at - created_at = interval '365 days' \
                AND last_used_at = created_at FROM trusted_devices WHERE token_hash = $1";
    assert!(on_device(db, &token, year).await);
    let plain = "SELECT count(*) FROM trusted_devices WHERE token_hash = $1";
    let query = sqlx::query_scalar::<_, i64>(plain).bind(token.as_bytes().to_vec());
    assert_eq!(query.fetch_one(db.pool()).await.unwrap(), 0);
    assert_eq!(
        check(db, &token, " Ann@Example.com ").await,
        Some(ann.user_id)
    );
    assert!(owns(db, &token, ann.user_id).await);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn checking_touches_last_used() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let token = issue(db, ann.user_id).await;
    execute(
        db,
        "UPDATE trusted_devices SET last_used_at = now() - interval '3 days'",
    )
    .await;
    assert_eq!(
        check(db, &token, "ann@example.com").await,
        Some(ann.user_id)
    );
    let fresh = "SELECT last_used_at > now() - interval '5 seconds' \
                 FROM trusted_devices WHERE token_hash = $1";
    assert!(on_device(db, &token, fresh).await);
    assert_eq!(check(db, &Token::generate(), "ann@example.com").await, None);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn expired_foreign_and_disabled_devices_are_rejected() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let bob = person(db, "bob@example.com").await;
    let token = issue(db, ann.user_id).await;
    assert_eq!(check(db, &token, "bob@example.com").await, None);
    assert!(!owns(db, &token, bob.user_id).await);
    let bobs = issue(db, bob.user_id).await;
    execute(
        db,
        "UPDATE trusted_devices SET expires_at = now() + interval '1 minute'",
    )
    .await;
    assert_eq!(
        check(db, &token, "ann@example.com").await,
        Some(ann.user_id)
    );
    execute(db, "UPDATE trusted_devices SET expires_at = now()").await;
    assert_eq!(check(db, &token, "ann@example.com").await, None);
    assert!(!owns(db, &token, ann.user_id).await);
    execute(
        db,
        "UPDATE trusted_devices SET expires_at = now() + interval '1 day'",
    )
    .await;
    let sql = format!(
        "UPDATE users SET disabled_at = now() WHERE id = '{}'",
        bob.user_id
    );
    execute(db, &sql).await;
    assert_eq!(check(db, &bobs, "bob@example.com").await, None);
    assert_eq!(
        check(db, &token, "ann@example.com").await,
        Some(ann.user_id)
    );
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn a_user_keeps_the_twenty_most_recent_devices() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    let bob = person(db, "bob@example.com").await;
    let bobs = issue(db, bob.user_id).await;
    let mut tokens = Vec::new();
    for n in 0..20 {
        let token = issue(db, ann.user_id).await;
        let sql = "UPDATE trusted_devices SET last_used_at = now() - make_interval(days => $2) \
                   WHERE token_hash = $1";
        let query = sqlx::query(sql).bind(token.hash().to_vec()).bind(30 - n);
        query.execute(db.pool()).await.unwrap();
        tokens.push(token);
    }
    let mine = "SELECT count(*) FROM trusted_devices WHERE user_id = (SELECT id FROM users \
                WHERE email = 'ann@example.com')";
    assert_eq!(count(db, mine).await, 20);
    let newest = issue(db, ann.user_id).await;
    assert_eq!(count(db, mine).await, 20);
    assert_eq!(check(db, &tokens[0], "ann@example.com").await, None);
    for token in tokens.iter().skip(1).chain([&newest]) {
        assert_eq!(check(db, token, "ann@example.com").await, Some(ann.user_id));
    }
    assert_eq!(check(db, &bobs, "bob@example.com").await, Some(bob.user_id));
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
async fn retention_prunes_old_events_and_expired_devices() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ann = person(db, "ann@example.com").await;
    for table in ["trusted_devices", "auth_events"] {
        assert!(
            tenant_select_fails(db, ann.organization_id, table).await,
            "{table}"
        );
    }
    let context = EventContext::new("192.0.2.1".parse().unwrap(), None, false);
    for _ in 0..3 {
        record(db, EventKind::Logout, Some(ann.user_id), &context)
            .await
            .unwrap();
    }
    let (kept, expired) = (issue(db, ann.user_id).await, issue(db, ann.user_id).await);
    let sql = "UPDATE trusted_devices SET expires_at = now() WHERE token_hash = $1";
    let query = sqlx::query(sql).bind(expired.hash().to_vec());
    query.execute(db.pool()).await.unwrap();
    execute(
        db,
        "UPDATE auth_events SET created_at = now() - interval '180 days' WHERE id = 1",
    )
    .await;
    execute(
        db,
        "UPDATE auth_events SET created_at = now() - interval '179 days' WHERE id = 2",
    )
    .await;
    prune(db).await.unwrap();
    assert_eq!(
        count(db, "SELECT count(*) FROM auth_events WHERE id IN (2, 3)").await,
        2
    );
    assert_eq!(count(db, "SELECT count(*) FROM auth_events").await, 2);
    assert!(owns(db, &kept, ann.user_id).await);
    assert_eq!(count(db, "SELECT count(*) FROM trusted_devices").await, 1);
    execute(
        db,
        "UPDATE auth_events SET created_at = now() - interval '181 days'",
    )
    .await;
    let input = LoginInput {
        email: "ann@example.com".into(),
        password: "correct horse battery".into(),
        ip: "192.0.2.1".parse().unwrap(),
        user_agent: None,
        device: Some(kept),
    };
    auth::login(db, None, input).await.unwrap();
    let kinds = "SELECT string_agg(kind, ' ' ORDER BY id) FROM auth_events";
    let kinds: String = sqlx::query_scalar(kinds)
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(kinds, "login_succeeded");
    assert!(!prune_if_due(db).await.unwrap());
    test.drop_db().await.unwrap();
}
