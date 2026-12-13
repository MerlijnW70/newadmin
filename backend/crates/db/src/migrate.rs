use sha2::{Digest, Sha256};
use sqlx::migrate::Migrator;

use crate::{Db, DbError};

static MIGRATOR: Migrator = sqlx::migrate!("../../migrations");

impl Db {
    pub async fn migrate(&self) -> Result<(), DbError> {
        MIGRATOR.run(self.pool()).await?;
        Ok(())
    }
}

pub fn migrations_identity() -> String {
    migrations_identity_of(
        MIGRATOR
            .iter()
            .map(|migration| (migration.version, migration.checksum.as_ref())),
    )
}

pub fn migrations_identity_of<'a>(migrations: impl IntoIterator<Item = (i64, &'a [u8])>) -> String {
    let mut pairs: Vec<(i64, &[u8])> = migrations.into_iter().collect();
    pairs.sort_by_key(|(version, _)| *version);
    let mut hasher = Sha256::new();
    for (version, checksum) in pairs {
        hasher.update(version.to_be_bytes());
        hasher.update(checksum);
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
