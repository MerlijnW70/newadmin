pub mod clock;
mod migrate;
mod pool;
#[cfg(feature = "testing")]
pub mod template;
mod tenant;
#[cfg(feature = "testing")]
pub mod testing;

pub use migrate::{migrations_identity, migrations_identity_of};
pub use pool::{ACQUIRE_TIMEOUT, Db, IDLE_TIMEOUT, PING_TIMEOUT};
pub use tenant::{SystemTx, TenantTx};
#[cfg(feature = "testing")]
pub use testing::TestDb;

use kernel::AppError;
use kernel::Code;

pub const UNIQUE_VIOLATION: &str = "23505";
pub const RAISE_EXCEPTION: &str = "P0001";
pub const IMMUTABLE_PREFIX: &str = "immutable:";
pub const FINALIZED_IMMUTABLE: Code = Code::new("finalized_immutable");
pub const CONFLICT: Code = Code::new("conflict");

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("database unavailable: {0}")]
    Unavailable(String),
    #[error("database operation timed out")]
    Timeout,
    #[error("unique violation: {0}")]
    UniqueViolation(String),
    #[error("database error: {0}")]
    Query(String),
    #[error("immutable record: {0}")]
    Immutable(String),
    #[error("migration failed: {0}")]
    Migrate(String),
}

impl From<sqlx::Error> for DbError {
    fn from(error: sqlx::Error) -> Self {
        match &error {
            sqlx::Error::Database(db_error)
                if db_error.code().as_deref() == Some(UNIQUE_VIOLATION) =>
            {
                DbError::UniqueViolation(db_error.message().to_string())
            }
            sqlx::Error::Database(db_error)
                if db_error.code().as_deref() == Some(RAISE_EXCEPTION)
                    && db_error.message().starts_with(IMMUTABLE_PREFIX) =>
            {
                DbError::Immutable(db_error.message().to_string())
            }
            sqlx::Error::Io(_)
            | sqlx::Error::Tls(_)
            | sqlx::Error::PoolTimedOut
            | sqlx::Error::PoolClosed
            | sqlx::Error::WorkerCrashed => DbError::Unavailable(error.to_string()),
            _ => DbError::Query(error.to_string()),
        }
    }
}

impl From<sqlx::migrate::MigrateError> for DbError {
    fn from(error: sqlx::migrate::MigrateError) -> Self {
        DbError::Migrate(error.to_string())
    }
}

impl From<DbError> for AppError {
    fn from(error: DbError) -> Self {
        match error {
            DbError::Unavailable(_) | DbError::Timeout => AppError::Unavailable,
            DbError::UniqueViolation(_) => AppError::Conflict {
                code: CONFLICT,
                message: "Resource already exists".into(),
            },
            DbError::Immutable(_) => AppError::Conflict {
                code: FINALIZED_IMMUTABLE,
                message: "A finalized record cannot be changed".into(),
            },
            DbError::Query(_) | DbError::Migrate(_) => AppError::Internal(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn io_error() -> sqlx::Error {
        sqlx::Error::Io(std::io::Error::from(std::io::ErrorKind::ConnectionRefused))
    }

    #[test]
    fn connection_and_pool_errors_are_unavailable() {
        let errors = [
            io_error(),
            sqlx::Error::Tls("handshake failed".into()),
            sqlx::Error::PoolTimedOut,
            sqlx::Error::PoolClosed,
            sqlx::Error::WorkerCrashed,
        ];
        for error in errors {
            let message = error.to_string();
            let db_error = DbError::from(error);
            assert!(matches!(&db_error, DbError::Unavailable(m) if *m == message));
            assert_eq!(AppError::from(db_error), AppError::Unavailable);
        }
    }

    #[test]
    fn other_errors_are_internal_with_their_detail() {
        let errors = [
            sqlx::Error::RowNotFound,
            sqlx::Error::Protocol("bad message".into()),
            sqlx::Error::Configuration("bad option".into()),
        ];
        for error in errors {
            let message = error.to_string();
            let db_error = DbError::from(error);
            assert!(matches!(&db_error, DbError::Query(m) if *m == message));
            assert_eq!(
                AppError::from(db_error),
                AppError::Internal(format!("database error: {message}"))
            );
        }
    }

    #[test]
    fn timeouts_are_unavailable() {
        assert_eq!(DbError::Timeout.to_string(), "database operation timed out");
        assert_eq!(AppError::from(DbError::Timeout), AppError::Unavailable);
    }

    #[test]
    fn unique_violations_are_generic_conflicts() {
        let error = AppError::from(DbError::UniqueViolation("key (email)=(a@b)".into()));
        assert_eq!(
            error,
            AppError::Conflict {
                code: CONFLICT,
                message: "Resource already exists".into(),
            }
        );
    }

    #[test]
    fn immutable_errors_are_finalized_conflicts() {
        let db_error = DbError::Immutable("immutable: document 1 is finalized".into());
        assert_eq!(
            db_error.to_string(),
            "immutable record: immutable: document 1 is finalized"
        );
        assert_eq!(
            AppError::from(db_error),
            AppError::Conflict {
                code: FINALIZED_IMMUTABLE,
                message: "A finalized record cannot be changed".into(),
            }
        );
        assert_eq!((RAISE_EXCEPTION, IMMUTABLE_PREFIX), ("P0001", "immutable:"));
    }

    #[test]
    fn migration_errors_are_internal() {
        let db_error = DbError::from(sqlx::migrate::MigrateError::VersionMissing(7));
        let detail = db_error.to_string();
        assert!(detail.starts_with("migration failed: "), "{detail}");
        assert!(detail.contains('7'), "{detail}");
        assert_eq!(AppError::from(db_error), AppError::Internal(detail));
    }
}
