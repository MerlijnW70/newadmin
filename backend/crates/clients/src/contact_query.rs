use db::{Db, DbError};
use kernel::{AppError, AppResult, TenantId};
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::contact::{CONTACT_COLUMNS, Contact};

pub async fn contacts_of(conn: &mut PgConnection, client_id: Uuid) -> AppResult<Vec<Contact>> {
    let sql = format!(
        "SELECT {CONTACT_COLUMNS} FROM client_contacts WHERE client_id = $1 \
         ORDER BY is_primary DESC, seq"
    );
    let contacts = sqlx::query_as(&sql)
        .bind(client_id)
        .fetch_all(conn)
        .await
        .map_err(DbError::from)?;
    Ok(contacts)
}

pub async fn list_contacts(db: &Db, tenant: TenantId, client_id: Uuid) -> AppResult<Vec<Contact>> {
    let mut tx = db.tenant_tx(tenant).await?;
    let known: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM clients WHERE id = $1)")
        .bind(client_id)
        .fetch_one(tx.conn())
        .await
        .map_err(DbError::from)?;
    if !known {
        return Err(AppError::NotFound);
    }
    let contacts = contacts_of(tx.conn(), client_id).await?;
    tx.commit().await?;
    Ok(contacts)
}
