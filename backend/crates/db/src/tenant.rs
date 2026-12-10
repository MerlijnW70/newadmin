use kernel::TenantId;
use sqlx::{PgConnection, Postgres, Transaction};

use crate::{Db, DbError};

pub struct TenantTx<'a> {
    tx: Transaction<'a, Postgres>,
    tenant: TenantId,
}

impl TenantTx<'_> {
    pub fn tenant(&self) -> TenantId {
        self.tenant
    }

    pub fn conn(&mut self) -> &mut PgConnection {
        &mut self.tx
    }

    pub async fn commit(self) -> Result<(), DbError> {
        self.tx.commit().await?;
        Ok(())
    }

    pub async fn rollback(self) -> Result<(), DbError> {
        self.tx.rollback().await?;
        Ok(())
    }
}

pub struct SystemTx<'a> {
    tx: Transaction<'a, Postgres>,
}

impl SystemTx<'_> {
    pub fn conn(&mut self) -> &mut PgConnection {
        &mut self.tx
    }

    pub async fn commit(self) -> Result<(), DbError> {
        self.tx.commit().await?;
        Ok(())
    }

    pub async fn rollback(self) -> Result<(), DbError> {
        self.tx.rollback().await?;
        Ok(())
    }
}

impl Db {
    pub async fn tenant_tx(&self, tenant: TenantId) -> Result<TenantTx<'_>, DbError> {
        let mut tx = self.pool().begin().await?;
        sqlx::query("SET LOCAL ROLE app_tenant")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SELECT set_config('app.tenant_id', $1, true)")
            .bind(tenant.to_string())
            .execute(&mut *tx)
            .await?;
        Ok(TenantTx { tx, tenant })
    }

    pub async fn system_tx(&self) -> Result<SystemTx<'_>, DbError> {
        let tx = self.pool().begin().await?;
        Ok(SystemTx { tx })
    }
}
