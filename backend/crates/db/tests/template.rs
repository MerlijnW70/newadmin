#![cfg(test)]

use std::time::Duration;

use db::template::{TEMPLATE_LOCK_KEY, TEMPLATE_PREFIX, resolve_template, template, template_name};
use db::testing::{
    ADMIN_APPLICATION_PREFIX, admin_application_name, admin_url, copy_database, with_database,
};
use db::{Db, DbError, TestDb, migrations_identity, migrations_identity_of};
use sha2::{Digest, Sha256};
use sqlx::{Connection, PgConnection};
use tokio::sync::RwLock;

type DatabaseState = (i64, bool, bool);

static SHARED_ADMIN: RwLock<()> = RwLock::const_new(());

async fn admin() -> PgConnection {
    PgConnection::connect(&admin_url()).await.unwrap()
}

fn scratch_name(tag: &str) -> String {
    format!("test_scratch_{tag}_{}", uuid::Uuid::new_v4().simple())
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

async fn applied(db: &Db) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations")
        .fetch_one(db.pool())
        .await
        .unwrap()
}

async fn database_state(name: &str) -> Vec<DatabaseState> {
    let mut admin = admin().await;
    let rows = sqlx::query_as(
        "SELECT oid::int8, datistemplate, datallowconn FROM pg_database WHERE datname = $1",
    )
    .bind(name)
    .fetch_all(&mut admin)
    .await
    .unwrap();
    admin.close().await.unwrap();
    rows
}

async fn drop_database(name: &str) {
    let mut admin = admin().await;
    for statement in [
        format!("ALTER DATABASE \"{name}\" IS_TEMPLATE false"),
        format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"),
    ] {
        sqlx::query(&statement).execute(&mut admin).await.unwrap();
    }
    admin.close().await.unwrap();
}

async fn copy_and_connect(template: &str) -> (String, Db) {
    let name = scratch_name("copy");
    copy_database(template, &name).await.unwrap();
    let db = Db::connect(&with_database(&admin_url(), &name), 2)
        .await
        .unwrap();
    (name, db)
}

async fn assert_ready_template(name: &str) -> i64 {
    let state = database_state(name).await;
    assert_eq!(state.len(), 1, "{state:?}");
    let (oid, is_template, allows_connections) = state[0];
    assert!(is_template);
    assert!(!allows_connections);
    let (copy, db) = copy_and_connect(name).await;
    assert_eq!(applied(&db).await, migration_files());
    db.pool().close().await;
    drop_database(&copy).await;
    oid
}

async fn organizations_with_slug(db: &Db, slug: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM organizations WHERE slug = $1")
        .bind(slug)
        .fetch_one(db.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn e1_test_databases_are_independent_copies_of_one_template() {
    let _shared = SHARED_ADMIN.read().await;
    let first = TestDb::create().await.unwrap();
    let second = TestDb::create().await.unwrap();
    let name = template().await.unwrap();
    assert!(std::ptr::eq(name, template().await.unwrap()));
    assert_eq!(name, template_name());
    let identity = migrations_identity();
    assert_eq!(
        name,
        format!("test_template_{}", identity.get(..16).unwrap())
    );
    assert_eq!(TEMPLATE_PREFIX, "test_template_");
    let state = database_state(name).await;
    assert_eq!(state.len(), 1);
    assert!(state[0].1);
    assert!(!state[0].2);
    assert_eq!(applied(first.db()).await, migration_files());
    assert_eq!(applied(second.db()).await, migration_files());
    sqlx::query("INSERT INTO organizations (name, slug) VALUES ('First', 'first-only')")
        .execute(first.db().pool())
        .await
        .unwrap();
    assert_eq!(organizations_with_slug(first.db(), "first-only").await, 1);
    assert_eq!(organizations_with_slug(second.db(), "first-only").await, 0);
    first.drop_db().await.unwrap();
    second.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_concurrent_resolution_builds_one_template() {
    let _shared = SHARED_ADMIN.read().await;
    let name = scratch_name("e2");
    let url = admin_url();
    let (left, right) = tokio::join!(resolve_template(&url, &name), resolve_template(&url, &name));
    left.unwrap();
    right.unwrap();
    assert_ready_template(&name).await;
    drop_database(&name).await;
}

#[tokio::test]
async fn e2_resolution_waits_for_the_advisory_lock() {
    let _shared = SHARED_ADMIN.read().await;
    let name = scratch_name("lock");
    let mut holder = admin().await;
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(TEMPLATE_LOCK_KEY)
        .execute(&mut holder)
        .await
        .unwrap();
    let url = admin_url();
    let task_name = name.clone();
    let resolving = tokio::spawn(async move { resolve_template(&url, &task_name).await });
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!resolving.is_finished());
    assert!(database_state(&name).await.is_empty());
    sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(TEMPLATE_LOCK_KEY)
        .execute(&mut holder)
        .await
        .unwrap();
    holder.close().await.unwrap();
    resolving.await.unwrap().unwrap();
    assert_ready_template(&name).await;
    drop_database(&name).await;
}

#[tokio::test]
async fn e2_ready_template_is_reused() {
    let _shared = SHARED_ADMIN.read().await;
    let name = scratch_name("reuse");
    resolve_template(&admin_url(), &name).await.unwrap();
    let before = assert_ready_template(&name).await;
    resolve_template(&admin_url(), &name).await.unwrap();
    assert_eq!(assert_ready_template(&name).await, before);
    drop_database(&name).await;
}

#[tokio::test]
async fn e3_half_built_template_is_dropped_and_rebuilt() {
    let _shared = SHARED_ADMIN.read().await;
    let name = scratch_name("e3");
    let mut admin = admin().await;
    sqlx::query(&format!("CREATE DATABASE \"{name}\""))
        .execute(&mut admin)
        .await
        .unwrap();
    admin.close().await.unwrap();
    let mut half = PgConnection::connect(&with_database(&admin_url(), &name))
        .await
        .unwrap();
    sqlx::query("CREATE TABLE half_built_marker (id int)")
        .execute(&mut half)
        .await
        .unwrap();
    half.close().await.unwrap();
    let before = database_state(&name).await;
    assert_eq!(before.len(), 1);
    assert!(!before[0].1);
    resolve_template(&admin_url(), &name).await.unwrap();
    assert_ne!(assert_ready_template(&name).await, before[0].0);
    let (copy, db) = copy_and_connect(&name).await;
    let marker: Option<String> =
        sqlx::query_scalar("SELECT to_regclass('half_built_marker')::text")
            .fetch_one(db.pool())
            .await
            .unwrap();
    assert_eq!(marker, None);
    db.pool().close().await;
    drop_database(&copy).await;
    drop_database(&name).await;
}

#[test]
fn e4_identity_is_a_stable_sha256_over_versions_and_checksums() {
    let migrations: [(i64, &[u8]); 2] = [(1, &[1, 2]), (2, &[3])];
    let identity = migrations_identity_of(migrations);
    assert_eq!(identity.len(), 64);
    assert!(
        identity
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
    );
    assert_eq!(migrations_identity_of(migrations), identity);
    let mut hasher = Sha256::new();
    hasher.update(1i64.to_be_bytes());
    hasher.update([1u8, 2]);
    hasher.update(2i64.to_be_bytes());
    hasher.update([3u8]);
    let expected: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(identity, expected);
    let reversed: [(i64, &[u8]); 2] = [(2, &[3]), (1, &[1, 2])];
    assert_eq!(migrations_identity_of(reversed), identity);
    let other_checksum: [(i64, &[u8]); 2] = [(1, &[1, 2]), (2, &[4])];
    assert_ne!(migrations_identity_of(other_checksum), identity);
    let other_version: [(i64, &[u8]); 2] = [(1, &[1, 2]), (3, &[3])];
    assert_ne!(migrations_identity_of(other_version), identity);
    let embedded = migrations_identity();
    assert_eq!(embedded.len(), 64);
    assert_eq!(migrations_identity(), embedded);
}

#[tokio::test]
async fn copy_retries_while_the_source_is_in_use() {
    let _shared = SHARED_ADMIN.read().await;
    let source = scratch_name("busy");
    let mut admin = admin().await;
    sqlx::query(&format!("CREATE DATABASE \"{source}\""))
        .execute(&mut admin)
        .await
        .unwrap();
    admin.close().await.unwrap();
    let holder = PgConnection::connect(&with_database(&admin_url(), &source))
        .await
        .unwrap();
    let release = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(6)).await;
        holder.close().await.unwrap();
    });
    let target = scratch_name("busy_copy");
    copy_database(&source, &target).await.unwrap();
    release.await.unwrap();
    assert_eq!(database_state(&target).await.len(), 1);
    drop_database(&target).await;
    drop_database(&source).await;
}

#[tokio::test]
async fn copy_returns_other_errors_at_once() {
    let _shared = SHARED_ADMIN.read().await;
    let target = scratch_name("missing_copy");
    let error = copy_database(&scratch_name("missing"), &target)
        .await
        .unwrap_err();
    assert!(
        matches!(&error, DbError::Query(message) if message.contains("does not exist")),
        "{error}"
    );
    assert!(database_state(&target).await.is_empty());
}

async fn admin_backends() -> Vec<i32> {
    let mut admin = admin().await;
    let pids = sqlx::query_scalar(
        "SELECT pid FROM pg_stat_activity WHERE application_name = $1 ORDER BY pid",
    )
    .bind(admin_application_name())
    .fetch_all(&mut admin)
    .await
    .unwrap();
    admin.close().await.unwrap();
    pids
}

#[tokio::test]
async fn r4b_one_admin_connection_is_reused_and_reconnects_when_broken() {
    let _exclusive = SHARED_ADMIN.write().await;
    assert_eq!(
        admin_application_name(),
        format!("test_admin_{}", std::process::id())
    );
    assert_eq!(ADMIN_APPLICATION_PREFIX, "test_admin_");
    let first = TestDb::create().await.unwrap();
    let pids = admin_backends().await;
    assert_eq!(pids.len(), 1, "{pids:?}");
    let second = TestDb::create().await.unwrap();
    first.drop_db().await.unwrap();
    assert_eq!(admin_backends().await, pids);
    let mut admin = admin().await;
    let terminated: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1, 5000)")
        .bind(pids[0])
        .fetch_one(&mut admin)
        .await
        .unwrap();
    admin.close().await.unwrap();
    assert!(terminated);
    assert!(admin_backends().await.is_empty());
    let name: String = sqlx::query_scalar("SELECT current_database()::text")
        .fetch_one(second.db().pool())
        .await
        .unwrap();
    second.drop_db().await.unwrap();
    assert!(database_state(&name).await.is_empty());
    let after = admin_backends().await;
    assert_eq!(after.len(), 1, "{after:?}");
    assert_ne!(after, pids);
}
