#![cfg(test)]

use db::CONFLICT;
use db::{Db, DbError, TestDb};
use kernel::{AppError, MembershipRole, TenantId, UserId};
use sqlx::PgConnection;

const RLS_VIOLATION: &str = "42501";
const CHECK_VIOLATION: &str = "23514";

struct Seed {
    a: TenantId,
    b: TenantId,
    a1: UserId,
    b1: UserId,
}

async fn insert_org(conn: &mut PgConnection, name: &str, slug: &str) -> Result<TenantId, DbError> {
    let id: String = sqlx::query_scalar(
        "INSERT INTO organizations (name, slug) VALUES ($1, $2) RETURNING id::text",
    )
    .bind(name)
    .bind(slug)
    .fetch_one(conn)
    .await?;
    Ok(TenantId::from_uuid(id.parse().unwrap()))
}

async fn insert_user(conn: &mut PgConnection, email: &str) -> Result<UserId, DbError> {
    let id: String = sqlx::query_scalar(
        "INSERT INTO users (email, display_name) VALUES ($1, $1) RETURNING id::text",
    )
    .bind(email)
    .fetch_one(conn)
    .await?;
    Ok(UserId::from_uuid(id.parse().unwrap()))
}

async fn insert_membership(
    conn: &mut PgConnection,
    org: TenantId,
    user: UserId,
    role: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1::uuid, $2::uuid, $3)",
    )
    .bind(org.to_string())
    .bind(user.to_string())
    .bind(role)
    .execute(conn)
    .await?;
    Ok(())
}

async fn seed(db: &Db) -> Seed {
    let mut tx = db.system_tx().await.unwrap();
    let a = insert_org(tx.conn(), "Org A", "org-a").await.unwrap();
    let b = insert_org(tx.conn(), "Org B", "org-b").await.unwrap();
    let a1 = insert_user(tx.conn(), "a1@example.com").await.unwrap();
    let b1 = insert_user(tx.conn(), "b1@example.com").await.unwrap();
    insert_membership(tx.conn(), a, a1, "owner").await.unwrap();
    insert_membership(tx.conn(), b, b1, "member").await.unwrap();
    tx.commit().await.unwrap();
    Seed { a, b, a1, b1 }
}

async fn texts(conn: &mut PgConnection, sql: &str) -> Vec<String> {
    sqlx::query_scalar(sql).fetch_all(conn).await.unwrap()
}

async fn org_ids(conn: &mut PgConnection) -> Vec<String> {
    texts(conn, "SELECT id::text FROM organizations ORDER BY name").await
}

async fn user_ids(conn: &mut PgConnection) -> Vec<String> {
    texts(conn, "SELECT id::text FROM users ORDER BY email").await
}

async fn memberships(conn: &mut PgConnection) -> Vec<String> {
    texts(
        conn,
        "SELECT organization_id::text || '/' || user_id::text || '/' || role \
         FROM memberships ORDER BY organization_id, user_id",
    )
    .await
}

async fn system_memberships_of(db: &Db, org: TenantId) -> Vec<String> {
    let mut tx = db.system_tx().await.unwrap();
    let rows = sqlx::query_scalar(
        "SELECT user_id::text FROM memberships WHERE organization_id = $1::uuid ORDER BY user_id",
    )
    .bind(org.to_string())
    .fetch_all(tx.conn())
    .await
    .unwrap();
    tx.commit().await.unwrap();
    rows
}

async fn system_org_name(db: &Db, org: TenantId) -> String {
    let mut tx = db.system_tx().await.unwrap();
    let name = sqlx::query_scalar("SELECT name FROM organizations WHERE id = $1::uuid")
        .bind(org.to_string())
        .fetch_one(tx.conn())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    name
}

fn sqlstate(error: &sqlx::Error) -> Option<String> {
    error
        .as_database_error()
        .and_then(|db_error| db_error.code())
        .map(|code| code.to_string())
}

fn sorted(mut values: Vec<String>) -> Vec<String> {
    values.sort();
    values
}

#[tokio::test]
async fn e1_tenant_sees_only_its_own_rows() {
    let test_db = TestDb::create().await.unwrap();
    let s = seed(test_db.db()).await;
    let mut system = test_db.db().system_tx().await.unwrap();
    assert_eq!(org_ids(system.conn()).await.len(), 2);
    assert_eq!(user_ids(system.conn()).await.len(), 2);
    assert_eq!(memberships(system.conn()).await.len(), 2);
    system.rollback().await.unwrap();

    let mut tx = test_db.db().tenant_tx(s.a).await.unwrap();
    assert_eq!(tx.tenant(), s.a);
    assert_eq!(org_ids(tx.conn()).await, [s.a.to_string()]);
    assert_eq!(user_ids(tx.conn()).await, [s.a1.to_string()]);
    assert_eq!(
        memberships(tx.conn()).await,
        [format!("{}/{}/owner", s.a, s.a1)]
    );
    tx.rollback().await.unwrap();

    let mut tx = test_db.db().tenant_tx(s.b).await.unwrap();
    assert_eq!(tx.tenant(), s.b);
    assert_eq!(org_ids(tx.conn()).await, [s.b.to_string()]);
    assert_eq!(user_ids(tx.conn()).await, [s.b1.to_string()]);
    assert_eq!(
        memberships(tx.conn()).await,
        [format!("{}/{}/member", s.b, s.b1)]
    );
    tx.rollback().await.unwrap();
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_other_tenant_rows_cannot_be_read_or_updated() {
    let test_db = TestDb::create().await.unwrap();
    let s = seed(test_db.db()).await;
    let mut tx = test_db.db().tenant_tx(s.a).await.unwrap();
    let found = texts(
        tx.conn(),
        &format!("SELECT id::text FROM organizations WHERE id = '{}'", s.b),
    )
    .await;
    assert!(found.is_empty(), "{found:?}");
    let other = sqlx::query("UPDATE organizations SET name = 'x' WHERE id = $1::uuid")
        .bind(s.b.to_string())
        .execute(tx.conn())
        .await
        .unwrap();
    assert_eq!(other.rows_affected(), 0);
    let own = sqlx::query("UPDATE organizations SET name = 'Org A2' WHERE id = $1::uuid")
        .bind(s.a.to_string())
        .execute(tx.conn())
        .await
        .unwrap();
    assert_eq!(own.rows_affected(), 1);
    let users = sqlx::query("UPDATE users SET display_name = 'x'")
        .execute(tx.conn())
        .await
        .unwrap();
    assert_eq!(users.rows_affected(), 1);
    tx.commit().await.unwrap();
    assert_eq!(system_org_name(test_db.db(), s.b).await, "Org B");
    assert_eq!(system_org_name(test_db.db(), s.a).await, "Org A2");
    let mut system = test_db.db().system_tx().await.unwrap();
    let names = texts(
        system.conn(),
        "SELECT display_name FROM users ORDER BY email",
    )
    .await;
    assert_eq!(names, ["x", "b1@example.com"]);
    system.commit().await.unwrap();
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e3_membership_for_another_tenant_is_rejected() {
    let test_db = TestDb::create().await.unwrap();
    let s = seed(test_db.db()).await;
    let mut tx = test_db.db().tenant_tx(s.a).await.unwrap();
    let error = insert_membership(tx.conn(), s.b, s.a1, "member")
        .await
        .unwrap_err();
    assert_eq!(sqlstate(&error).as_deref(), Some(RLS_VIOLATION), "{error}");
    drop(tx);
    assert_eq!(
        system_memberships_of(test_db.db(), s.b).await,
        [s.b1.to_string()]
    );

    let mut tx = test_db.db().tenant_tx(s.a).await.unwrap();
    insert_membership(tx.conn(), s.a, s.b1, "member")
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        system_memberships_of(test_db.db(), s.a).await,
        sorted(vec![s.a1.to_string(), s.b1.to_string()])
    );
    assert_eq!(
        system_memberships_of(test_db.db(), s.b).await,
        [s.b1.to_string()]
    );
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e4_tenant_cannot_insert_users() {
    let test_db = TestDb::create().await.unwrap();
    let s = seed(test_db.db()).await;
    let mut tx = test_db.db().tenant_tx(s.a).await.unwrap();
    let error = insert_user(tx.conn(), "new@example.com").await.unwrap_err();
    assert!(
        matches!(&error, DbError::Query(message) if message.contains("row-level security")),
        "{error:?}"
    );
    drop(tx);
    let mut system = test_db.db().system_tx().await.unwrap();
    assert_eq!(user_ids(system.conn()).await.len(), 2);
    system.commit().await.unwrap();
    test_db.drop_db().await.unwrap();
}

async fn counts(conn: &mut PgConnection) -> [usize; 3] {
    [
        org_ids(&mut *conn).await.len(),
        user_ids(&mut *conn).await.len(),
        memberships(&mut *conn).await.len(),
    ]
}

#[tokio::test]
async fn e5_missing_or_empty_tenant_setting_sees_nothing() {
    let test_db = TestDb::create().await.unwrap();
    seed(test_db.db()).await;
    let mut tx = test_db.db().system_tx().await.unwrap();
    sqlx::query("SET LOCAL ROLE app_tenant")
        .execute(tx.conn())
        .await
        .unwrap();
    let user: String = sqlx::query_scalar("SELECT current_user::text")
        .fetch_one(tx.conn())
        .await
        .unwrap();
    assert_eq!(user, "app_tenant");
    assert_eq!(counts(tx.conn()).await, [0, 0, 0]);
    sqlx::query("SELECT set_config('app.tenant_id', '', true)")
        .execute(tx.conn())
        .await
        .unwrap();
    assert_eq!(counts(tx.conn()).await, [0, 0, 0]);
    tx.rollback().await.unwrap();
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e6_pooled_connection_does_not_leak_the_tenant() {
    let test_db = TestDb::create().await.unwrap();
    let s = seed(test_db.db()).await;
    let admin_url = std::env::var(db::testing::TEST_DATABASE_URL_VAR)
        .unwrap_or_else(|_| db::testing::DEFAULT_TEST_DATABASE_URL.to_string());
    let name: String = sqlx::query_scalar("SELECT current_database()::text")
        .fetch_one(test_db.db().pool())
        .await
        .unwrap();
    let single = Db::connect(&db::testing::with_database(&admin_url, &name), 1)
        .await
        .unwrap();

    let mut tx = single.tenant_tx(s.a).await.unwrap();
    let (pid, user, setting): (i32, String, Option<String>) = sqlx::query_as(
        "SELECT pg_backend_pid(), current_user::text, current_setting('app.tenant_id', true)",
    )
    .fetch_one(tx.conn())
    .await
    .unwrap();
    assert_eq!(user, "app_tenant");
    assert_eq!(setting, Some(s.a.to_string()));
    sqlx::query("UPDATE organizations SET name = 'Committed'")
        .execute(tx.conn())
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let (after_pid, after_user, after_setting): (i32, String, Option<String>) = sqlx::query_as(
        "SELECT pg_backend_pid(), current_user::text, current_setting('app.tenant_id', true)",
    )
    .fetch_one(single.pool())
    .await
    .unwrap();
    assert_eq!(after_pid, pid);
    assert_ne!(after_user, "app_tenant");
    assert!(after_setting.unwrap_or_default().is_empty());
    assert_eq!(
        counts(&mut single.pool().acquire().await.unwrap()).await,
        [2, 2, 2]
    );
    single.pool().close().await;
    assert_eq!(system_org_name(test_db.db(), s.a).await, "Committed");
    assert_eq!(system_org_name(test_db.db(), s.b).await, "Org B");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e7_dropping_a_tenant_tx_rolls_back() {
    let test_db = TestDb::create().await.unwrap();
    let s = seed(test_db.db()).await;
    let mut tx = test_db.db().tenant_tx(s.a).await.unwrap();
    insert_membership(tx.conn(), s.a, s.b1, "admin")
        .await
        .unwrap();
    assert_eq!(memberships(tx.conn()).await.len(), 2);
    drop(tx);
    assert_eq!(
        system_memberships_of(test_db.db(), s.a).await,
        [s.a1.to_string()]
    );

    let mut tx = test_db.db().tenant_tx(s.a).await.unwrap();
    insert_membership(tx.conn(), s.a, s.b1, "admin")
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    assert_eq!(
        system_memberships_of(test_db.db(), s.a).await,
        [s.a1.to_string()]
    );

    let mut system = test_db.db().system_tx().await.unwrap();
    insert_org(system.conn(), "Org C", "org-c").await.unwrap();
    system.rollback().await.unwrap();
    let mut system = test_db.db().system_tx().await.unwrap();
    insert_org(system.conn(), "Org D", "org-d").await.unwrap();
    drop(system);
    let mut system = test_db.db().system_tx().await.unwrap();
    assert_eq!(org_ids(system.conn()).await.len(), 2);
    system.commit().await.unwrap();
    test_db.drop_db().await.unwrap();
}

fn conflict() -> AppError {
    AppError::Conflict {
        code: CONFLICT,
        message: "Resource already exists".into(),
    }
}

#[tokio::test]
async fn e8_duplicates_conflict_and_roles_are_checked() {
    let test_db = TestDb::create().await.unwrap();
    let s = seed(test_db.db()).await;

    let mut tx = test_db.db().system_tx().await.unwrap();
    let error = insert_org(tx.conn(), "Other", "ORG-A").await.unwrap_err();
    assert!(matches!(error, DbError::UniqueViolation(_)), "{error:?}");
    assert_eq!(AppError::from(error), conflict());
    drop(tx);

    let mut tx = test_db.db().system_tx().await.unwrap();
    let error = insert_user(tx.conn(), "A1@Example.COM").await.unwrap_err();
    assert!(matches!(error, DbError::UniqueViolation(_)), "{error:?}");
    assert_eq!(AppError::from(error), conflict());
    drop(tx);

    let mut tx = test_db.db().system_tx().await.unwrap();
    let error = insert_membership(tx.conn(), s.a, s.b1, "superuser")
        .await
        .unwrap_err();
    assert_eq!(
        sqlstate(&error).as_deref(),
        Some(CHECK_VIOLATION),
        "{error}"
    );
    drop(tx);

    let roles = [
        MembershipRole::Owner,
        MembershipRole::Admin,
        MembershipRole::Member,
        MembershipRole::Bookkeeper,
        MembershipRole::ReadOnly,
    ];
    let mut tx = test_db.db().system_tx().await.unwrap();
    for (index, role) in roles.iter().enumerate() {
        let user = insert_user(tx.conn(), &format!("role{index}@example.com"))
            .await
            .unwrap();
        insert_membership(tx.conn(), s.a, user, role.as_str())
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    assert_eq!(system_memberships_of(test_db.db(), s.a).await.len(), 6);
    test_db.drop_db().await.unwrap();
}

async fn check_insert(db: &Db, sql: &str, first: &str, second: &str) -> Option<String> {
    let mut tx = db.system_tx().await.unwrap();
    let result = sqlx::query(sql)
        .bind(first)
        .bind(second)
        .execute(tx.conn())
        .await;
    tx.rollback().await.unwrap();
    result.err().and_then(|error| sqlstate(&error))
}

#[tokio::test]
async fn e8_column_checks_reject_invalid_values() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let org = "INSERT INTO organizations (name, slug) VALUES ($1, $2)";
    let user = "INSERT INTO users (email, display_name) VALUES ($1, $2)";
    let check = Some(CHECK_VIOLATION.to_string());
    let long_name = "n".repeat(120);
    let longer_name = "n".repeat(121);
    let long_slug = format!("a{}", "b".repeat(62));
    let longer_slug = format!("a{}", "b".repeat(63));
    let long_email = format!("{}@example.com", "e".repeat(242));
    let longer_email = format!("{}@example.com", "e".repeat(243));
    assert_eq!(long_email.len(), 254);

    assert_eq!(check_insert(db, org, "N", "ab").await, None);
    assert_eq!(check_insert(db, org, &long_name, "a-1").await, None);
    assert_eq!(check_insert(db, org, "N", &long_slug).await, None);
    assert_eq!(check_insert(db, org, "", "ab").await, check);
    assert_eq!(check_insert(db, org, &longer_name, "ab").await, check);
    assert_eq!(check_insert(db, org, "N", "a").await, check);
    assert_eq!(check_insert(db, org, "N", "-ab").await, check);
    assert_eq!(check_insert(db, org, "N", "a_b").await, check);
    assert_eq!(check_insert(db, org, "N", &longer_slug).await, check);

    assert_eq!(check_insert(db, user, "a@b", "D").await, None);
    assert_eq!(check_insert(db, user, &long_email, &long_name).await, None);
    assert_eq!(check_insert(db, user, &longer_email, "D").await, check);
    assert_eq!(check_insert(db, user, "no-at-sign", "D").await, check);
    assert_eq!(check_insert(db, user, "a@b", "").await, check);
    assert_eq!(check_insert(db, user, "a@b", &longer_name).await, check);
    test_db.drop_db().await.unwrap();
}
