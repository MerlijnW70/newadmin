#![cfg(test)]

use std::time::Duration;

use db::CONFLICT;
use db::{ACQUIRE_TIMEOUT, Db, DbError, IDLE_TIMEOUT, PING_TIMEOUT, TestDb};
use kernel::AppError;

async fn extensions(db: &Db) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT extname::text FROM pg_extension \
         WHERE extname IN ('citext', 'pgcrypto') ORDER BY extname",
    )
    .fetch_all(db.pool())
    .await
    .unwrap()
}

async fn current_database(db: &Db) -> String {
    sqlx::query_scalar("SELECT current_database()::text")
        .fetch_one(db.pool())
        .await
        .unwrap()
}

async fn database_exists(db: &Db, name: &str) -> bool {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_database WHERE datname = $1)")
        .bind(name)
        .fetch_one(db.pool())
        .await
        .unwrap()
}

fn manifest_dir() -> std::path::PathBuf {
    let dir = std::env::var("CARGO_MANIFEST_DIR")
        .expect("CARGO_MANIFEST_DIR is not set; run this test with cargo test");
    std::path::PathBuf::from(dir)
}

fn migration_files() -> i64 {
    let dir = manifest_dir().join("../../migrations");
    let count = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "sql"))
        .count();
    i64::try_from(count).unwrap()
}

#[tokio::test]
async fn e1_test_db_is_reachable_and_has_the_extensions() {
    let test_db = TestDb::create().await.unwrap();
    test_db.db().ping().await.unwrap();
    assert_eq!(extensions(test_db.db()).await, ["citext", "pgcrypto"]);
    let name = current_database(test_db.db()).await;
    assert!(name.starts_with("test_"), "{name}");
    assert_eq!(name.len(), "test_".len() + 32, "{name}");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e1_pool_uses_the_configured_limits() {
    let test_db = TestDb::create().await.unwrap();
    let options = test_db.db().pool().options();
    assert_eq!(options.get_max_connections(), 5);
    assert_eq!(options.get_acquire_timeout(), ACQUIRE_TIMEOUT);
    assert_eq!(options.get_idle_timeout(), Some(IDLE_TIMEOUT));
    assert_eq!(ACQUIRE_TIMEOUT, Duration::from_secs(5));
    assert_eq!(IDLE_TIMEOUT, Duration::from_secs(600));
    assert_eq!(PING_TIMEOUT, Duration::from_secs(2));
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_migrate_twice_is_idempotent() {
    let test_db = TestDb::create().await.unwrap();
    test_db.db().migrate().await.unwrap();
    test_db.db().migrate().await.unwrap();
    assert_eq!(extensions(test_db.db()).await, ["citext", "pgcrypto"]);
    let applied: i64 = sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations")
        .fetch_one(test_db.db().pool())
        .await
        .unwrap();
    assert_eq!(applied, migration_files());
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e3_wrong_password_is_an_internal_error_without_the_password() {
    let error = Db::connect("postgres://app:wrong@127.0.0.1:55432/app", 1)
        .await
        .unwrap_err();
    assert!(!error.to_string().contains("wrong"), "{error}");
    assert!(!format!("{error:?}").contains("wrong"), "{error:?}");
    assert!(matches!(error, DbError::Query(_)), "{error:?}");
    let app_error = AppError::from(error);
    assert!(matches!(&app_error, AppError::Internal(detail) if !detail.contains("wrong")));
}

#[tokio::test]
async fn e3_unused_port_is_unavailable_without_the_password() {
    let error = Db::connect("postgres://app:wrong@127.0.0.1:1/app", 1)
        .await
        .unwrap_err();
    assert!(!error.to_string().contains("wrong"), "{error}");
    assert!(matches!(error, DbError::Unavailable(_)), "{error:?}");
    assert_eq!(AppError::from(error), AppError::Unavailable);
}

#[tokio::test]
async fn e3_ping_on_a_closed_pool_is_unavailable() {
    let test_db = TestDb::create().await.unwrap();
    let closed = test_db.db().clone();
    closed.pool().close().await;
    let error = closed.ping().await.unwrap_err();
    assert_eq!(AppError::from(error), AppError::Unavailable);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e4_unique_violation_is_a_conflict() {
    let test_db = TestDb::create().await.unwrap();
    let mut conn = test_db.db().pool().acquire().await.unwrap();
    sqlx::query("CREATE TEMP TABLE people (email citext UNIQUE)")
        .execute(&mut *conn)
        .await
        .unwrap();
    let insert = "INSERT INTO people (email) VALUES ('a@example.com')";
    sqlx::query(insert).execute(&mut *conn).await.unwrap();
    let error = sqlx::query("INSERT INTO people (email) VALUES ('A@example.com')")
        .execute(&mut *conn)
        .await
        .unwrap_err();
    let db_error = DbError::from(error);
    assert!(
        matches!(db_error, DbError::UniqueViolation(_)),
        "{db_error:?}"
    );
    assert_eq!(
        AppError::from(db_error),
        AppError::Conflict {
            code: CONFLICT,
            message: "Resource already exists".into(),
        }
    );
    drop(conn);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn other_database_errors_are_internal() {
    let test_db = TestDb::create().await.unwrap();
    let error = sqlx::query("SELECT * FROM missing_table")
        .execute(test_db.db().pool())
        .await
        .unwrap_err();
    let db_error = DbError::from(error);
    assert!(matches!(db_error, DbError::Query(_)), "{db_error:?}");
    assert!(matches!(AppError::from(db_error), AppError::Internal(_)));
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn drop_db_removes_the_database_even_with_open_connections() {
    let observer = TestDb::create().await.unwrap();
    let test_db = TestDb::create().await.unwrap();
    let name = current_database(test_db.db()).await;
    let admin_url = std::env::var(db::testing::TEST_DATABASE_URL_VAR)
        .unwrap_or_else(|_| db::testing::DEFAULT_TEST_DATABASE_URL.to_string());
    let url = db::testing::with_database(&admin_url, &name);
    let other = Db::connect(&url, 1).await.unwrap();
    other.ping().await.unwrap();
    assert!(database_exists(observer.db(), &name).await);
    test_db.drop_db().await.unwrap();
    assert!(!database_exists(observer.db(), &name).await);
    assert!(other.ping().await.is_err());
    observer.drop_db().await.unwrap();
}
