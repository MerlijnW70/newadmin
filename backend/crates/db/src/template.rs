use sqlx::{Connection, PgConnection};
use tokio::sync::OnceCell;

use crate::testing::{AdminTask, run_admin, with_database};
use crate::{Db, DbError, migrations_identity};

pub const TEMPLATE_PREFIX: &str = "test_template_";
pub const TEMPLATE_LOCK_KEY: i64 = 4_040_116_001;
const TEMPLATE_MAX_CONNECTIONS: u32 = 2;

static TEMPLATE: OnceCell<String> = OnceCell::const_new();

pub fn template_name() -> String {
    let identity: String = migrations_identity().chars().take(16).collect();
    format!("{TEMPLATE_PREFIX}{identity}")
}

pub async fn template() -> Result<&'static str, DbError> {
    let name = TEMPLATE
        .get_or_try_init(|| async {
            let name = template_name();
            run_admin(AdminTask::Template(name.clone())).await?;
            Ok::<String, DbError>(name)
        })
        .await?;
    Ok(name.as_str())
}

pub async fn resolve_template(admin_url: &str, name: &str) -> Result<(), DbError> {
    let mut admin = PgConnection::connect(admin_url).await?;
    let resolved = resolve_on(&mut admin, admin_url, name).await;
    let closed = admin.close().await;
    resolved?;
    closed?;
    Ok(())
}

pub(crate) async fn resolve_on(
    admin: &mut PgConnection,
    admin_url: &str,
    name: &str,
) -> Result<(), DbError> {
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(TEMPLATE_LOCK_KEY)
        .execute(&mut *admin)
        .await?;
    let built = ensure_template(admin, admin_url, name).await;
    let unlocked = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(TEMPLATE_LOCK_KEY)
        .execute(&mut *admin)
        .await;
    built?;
    unlocked?;
    Ok(())
}

async fn ensure_template(
    admin: &mut PgConnection,
    admin_url: &str,
    name: &str,
) -> Result<(), DbError> {
    let ready: Option<bool> =
        sqlx::query_scalar("SELECT datistemplate FROM pg_database WHERE datname = $1")
            .bind(name)
            .fetch_optional(&mut *admin)
            .await?;
    if ready == Some(true) {
        return Ok(());
    }
    sqlx::query(&format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"))
        .execute(&mut *admin)
        .await?;
    sqlx::query(&format!("CREATE DATABASE \"{name}\""))
        .execute(&mut *admin)
        .await?;
    let db = Db::connect(&with_database(admin_url, name), TEMPLATE_MAX_CONNECTIONS).await?;
    let migrated = db.migrate().await;
    db.pool().close().await;
    migrated?;
    sqlx::query(&format!(
        "ALTER DATABASE \"{name}\" WITH IS_TEMPLATE true ALLOW_CONNECTIONS false"
    ))
    .execute(&mut *admin)
    .await?;
    Ok(())
}
