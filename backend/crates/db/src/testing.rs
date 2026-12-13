use std::time::Duration;

use sqlx::{Connection, PgConnection};

use crate::template::template;
use crate::{Db, DbError};

pub const TEST_DATABASE_URL_VAR: &str = "APP_TEST_DATABASE_URL";
pub const DEFAULT_TEST_DATABASE_URL: &str = "postgres://app:app@127.0.0.1:55432/postgres";
pub const OBJECT_IN_USE: &str = "55006";
pub const COPY_ATTEMPTS: u32 = 20;
pub const COPY_BACKOFF: Duration = Duration::from_millis(50);
const TEST_MAX_CONNECTIONS: u32 = 5;

pub struct TestDb {
    db: Db,
    admin_url: String,
    name: String,
}

impl TestDb {
    pub async fn create() -> Result<TestDb, DbError> {
        let admin_url = admin_url();
        let template = template().await?;
        let name = format!("test_{}", uuid::Uuid::new_v4().simple());
        copy_database(&admin_url, template, &name).await?;
        let db = Db::connect(&with_database(&admin_url, &name), TEST_MAX_CONNECTIONS).await?;
        Ok(TestDb {
            db,
            admin_url,
            name,
        })
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    pub async fn drop_db(self) -> Result<(), DbError> {
        self.db.pool().close().await;
        let mut admin = PgConnection::connect(&self.admin_url).await?;
        sqlx::query(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
             WHERE datname = $1 AND pid <> pg_backend_pid()",
        )
        .bind(&self.name)
        .execute(&mut admin)
        .await?;
        sqlx::query(&format!("DROP DATABASE IF EXISTS \"{}\"", self.name))
            .execute(&mut admin)
            .await?;
        admin.close().await?;
        Ok(())
    }
}

pub fn admin_url() -> String {
    std::env::var(TEST_DATABASE_URL_VAR).unwrap_or_else(|_| DEFAULT_TEST_DATABASE_URL.to_string())
}

pub async fn copy_database(admin_url: &str, template: &str, name: &str) -> Result<(), DbError> {
    let mut admin = PgConnection::connect(admin_url).await?;
    let copied = copy_with_retry(&mut admin, template, name).await;
    let closed = admin.close().await;
    copied?;
    closed?;
    Ok(())
}

async fn copy_with_retry(
    admin: &mut PgConnection,
    template: &str,
    name: &str,
) -> Result<(), DbError> {
    let statement = format!("CREATE DATABASE \"{name}\" TEMPLATE \"{template}\"");
    let mut attempt = 1;
    loop {
        match sqlx::query(&statement).execute(&mut *admin).await {
            Ok(_) => return Ok(()),
            Err(error) if attempt < COPY_ATTEMPTS && is_in_use(&error) => {
                tokio::time::sleep(COPY_BACKOFF * attempt).await;
                attempt += 1;
            }
            Err(error) => return Err(error.into()),
        }
    }
}

fn is_in_use(error: &sqlx::Error) -> bool {
    matches!(error, sqlx::Error::Database(db_error) if db_error.code().as_deref() == Some(OBJECT_IN_USE))
}

pub fn with_database(url: &str, name: &str) -> String {
    let (base, query) = match url.split_once('?') {
        Some((base, query)) => (base, format!("?{query}")),
        None => (url, String::new()),
    };
    let authority = base.find("://").map_or(0, |index| index + 3);
    let server = match base[authority..].find('/') {
        Some(index) => &base[..authority + index],
        None => base,
    };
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
}
