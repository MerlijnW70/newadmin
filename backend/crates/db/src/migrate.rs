use crate::{Db, DbError};

impl Db {
    pub async fn migrate(&self) -> Result<(), DbError> {
        sqlx::migrate!("../../migrations").run(self.pool()).await?;
        Ok(())
    }
}
