use sqlx::{Connection, PgConnection};

use crate::{Db, DbError};

pub const TEST_DATABASE_URL_VAR: &str = "APP_TEST_DATABASE_URL";
pub const DEFAULT_TEST_DATABASE_URL: &str = "postgres://app:app@127.0.0.1:55432/postgres";
const TEST_MAX_CONNECTIONS: u32 = 5;

pub struct TestDb {
    db: Db,
    admin_url: String,
    name: String,
}

impl TestDb {
    pub async fn create() -> Result<TestDb, DbError> {
        let admin_url = std::env::var(TEST_DATABASE_URL_VAR)
            .unwrap_or_else(|_| DEFAULT_TEST_DATABASE_URL.to_string());
        let name = format!("test_{}", uuid::Uuid::new_v4().simple());
        let mut admin = PgConnection::connect(&admin_url).await?;
        sqlx::query(&format!("CREATE DATABASE \"{name}\""))
            .execute(&mut admin)
            .await?;
        admin.close().await?;
        let db = Db::connect(&with_database(&admin_url, &name), TEST_MAX_CONNECTIONS).await?;
        db.migrate().await?;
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
