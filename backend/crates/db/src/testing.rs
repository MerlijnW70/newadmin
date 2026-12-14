use std::sync::OnceLock;
use std::time::Duration;

use sqlx::postgres::PgConnectOptions;
use sqlx::{Connection, PgConnection};
use tokio::runtime::{Builder, Runtime};
use tokio::sync::Mutex;

use crate::template::{resolve_on, template};
use crate::{Db, DbError};

pub const TEST_DATABASE_URL_VAR: &str = "APP_TEST_DATABASE_URL";
pub const DEFAULT_TEST_DATABASE_URL: &str = "postgres://app:app@127.0.0.1:55432/postgres";
pub const ADMIN_APPLICATION_PREFIX: &str = "test_admin_";
pub const OBJECT_IN_USE: &str = "55006";
pub const COPY_ATTEMPTS: u32 = 20;
pub const COPY_BACKOFF: Duration = Duration::from_millis(50);
const TEST_MAX_CONNECTIONS: u32 = 5;

static ADMIN_RUNTIME: OnceLock<Result<Runtime, String>> = OnceLock::new();
static ADMIN: Mutex<Option<PgConnection>> = Mutex::const_new(None);

pub struct TestDb {
    db: Db,
    name: String,
}

impl TestDb {
    pub async fn create() -> Result<TestDb, DbError> {
        let template = template().await?;
        let name = format!("test_{}", uuid::Uuid::new_v4().simple());
        copy_database(template, &name).await?;
        let db = Db::connect(&with_database(&admin_url(), &name), TEST_MAX_CONNECTIONS).await?;
        Ok(TestDb { db, name })
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    pub async fn drop_db(self) -> Result<(), DbError> {
        self.db.pool().close().await;
        run_admin(AdminTask::Drop(self.name)).await
    }
}

pub(crate) enum AdminTask {
    Template(String),
    Copy { template: String, name: String },
    Drop(String),
}

impl AdminTask {
    async fn run(self, admin: &mut PgConnection, admin_url: &str) -> Result<(), DbError> {
        match self {
            AdminTask::Template(name) => resolve_on(admin, admin_url, &name).await,
            AdminTask::Copy { template, name } => copy_with_retry(admin, &template, &name).await,
            AdminTask::Drop(name) => drop_database(admin, &name).await,
        }
    }
}

pub fn admin_url() -> String {
    std::env::var(TEST_DATABASE_URL_VAR).unwrap_or_else(|_| DEFAULT_TEST_DATABASE_URL.to_string())
}

pub fn admin_application_name() -> String {
    format!("{ADMIN_APPLICATION_PREFIX}{}", std::process::id())
}

pub(crate) async fn run_admin(task: AdminTask) -> Result<(), DbError> {
    let handle = admin_runtime()?.spawn(async move {
        let admin_url = admin_url();
        let mut slot = ADMIN.lock().await;
        let admin = live_admin(&mut slot, &admin_url).await?;
        task.run(admin, &admin_url).await
    });
    handle
        .await
        .map_err(|error| DbError::Unavailable(error.to_string()))?
}

fn admin_runtime() -> Result<&'static Runtime, DbError> {
    ADMIN_RUNTIME
        .get_or_init(|| {
            Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(|error| DbError::Unavailable(error.clone()))
}

async fn live_admin<'a>(
    slot: &'a mut Option<PgConnection>,
    admin_url: &str,
) -> Result<&'a mut PgConnection, DbError> {
    if let Some(mut admin) = slot.take()
        && admin.ping().await.is_ok()
    {
        return Ok(slot.insert(admin));
    }
    let options = admin_url
        .parse::<PgConnectOptions>()?
        .application_name(&admin_application_name());
    Ok(slot.insert(PgConnection::connect_with(&options).await?))
}

pub async fn copy_database(template: &str, name: &str) -> Result<(), DbError> {
    run_admin(AdminTask::Copy {
        template: template.to_string(),
        name: name.to_string(),
    })
    .await
}

async fn copy_with_retry(
    admin: &mut PgConnection,
    template: &str,
    name: &str,
) -> Result<(), DbError> {
    let statement = format!("CREATE DATABASE \"{name}\" TEMPLATE \"{template}\"");
    let mut attempt = 1;
    loop {
        let error = match sqlx::query(&statement).execute(&mut *admin).await {
            Ok(_) => return Ok(()),
            Err(error) => error,
        };
        match copy_backoff(sql_state(&error).as_deref(), attempt) {
            Some(backoff) => {
                tokio::time::sleep(backoff).await;
                attempt += 1;
            }
            None => return Err(error.into()),
        }
    }
}

pub fn copy_backoff(code: Option<&str>, attempt: u32) -> Option<Duration> {
    (code == Some(OBJECT_IN_USE) && attempt < COPY_ATTEMPTS).then(|| COPY_BACKOFF * attempt)
}

fn sql_state(error: &sqlx::Error) -> Option<String> {
    match error {
        sqlx::Error::Database(db_error) => db_error.code().map(|code| code.into_owned()),
        _ => None,
    }
}

async fn drop_database(admin: &mut PgConnection, name: &str) -> Result<(), DbError> {
    sqlx::query(
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
         WHERE datname = $1 AND pid <> pg_backend_pid()",
    )
    .bind(name)
    .execute(&mut *admin)
    .await?;
    sqlx::query(&format!("DROP DATABASE IF EXISTS \"{name}\""))
        .execute(&mut *admin)
        .await?;
    Ok(())
}

pub fn with_database(url: &str, name: &str) -> String {
    let (base, query) = match url.split_once('?') {
        Some((base, query)) => (base, format!("?{query}")),
        None => (url, String::new()),
    };
    let authority = base.find("://").map_or(0, |index| index + 3);
    let server = base
        .get(authority..)
        .and_then(|rest| rest.find('/'))
        .and_then(|index| base.get(..authority + index))
        .unwrap_or(base);
    format!("{server}/{name}{query}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_database_replaces_only_the_database_name() {
        assert_eq!(
            with_database("postgres://a:b@h:1/postgres", "test_x"),
            "postgres://a:b@h:1/test_x"
        );
        assert_eq!(
            with_database("postgres://a:b@h:1/postgres?sslmode=disable", "test_y"),
            "postgres://a:b@h:1/test_y?sslmode=disable"
        );
        assert_eq!(
            with_database("postgres://a:b@h:1", "test_z"),
            "postgres://a:b@h:1/test_z"
        );
    }

    #[test]
    fn copy_backs_off_only_while_the_source_is_in_use() {
        for code in [
            None,
            Some("3D000"),
            Some("42P04"),
            Some("55000"),
            Some("55007"),
        ] {
            for attempt in 1..=COPY_ATTEMPTS {
                assert_eq!(copy_backoff(code, attempt), None, "{code:?} {attempt}");
            }
        }
        for attempt in 1..COPY_ATTEMPTS {
            assert_eq!(
                copy_backoff(Some(OBJECT_IN_USE), attempt),
                Some(COPY_BACKOFF * attempt)
            );
        }
        assert_eq!(copy_backoff(Some(OBJECT_IN_USE), COPY_ATTEMPTS), None);
        assert_eq!(copy_backoff(Some(OBJECT_IN_USE), COPY_ATTEMPTS + 1), None);
        assert_eq!(
            copy_backoff(Some(OBJECT_IN_USE), 3),
            Some(Duration::from_millis(150))
        );
    }
}
