use db::{Db, DbError};
use documents::{DocumentStatus, freeze};
use kernel::{AppError, TenantId};
use sqlx::types::Uuid;

use crate::reminders::tenants;

pub const BATCH: usize = 200;

async fn batch(db: &Db, tenant: TenantId) -> Result<usize, AppError> {
    let mut tx = db.tenant_tx(tenant).await?;
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM documents WHERE status <> $2 AND frozen_totals IS NULL \
         ORDER BY id LIMIT $1",
    )
    .bind(i64::try_from(BATCH).map_err(|e| AppError::Internal(e.to_string()))?)
    .bind(DocumentStatus::Draft.as_str())
    .fetch_all(tx.conn())
    .await
    .map_err(DbError::from)?;
    for id in &ids {
        let frozen = freeze(tx.conn(), *id).await?;
        sqlx::query("UPDATE documents SET frozen_totals = $2 WHERE id = $1")
            .bind(id)
            .bind(frozen)
            .execute(tx.conn())
            .await
            .map_err(DbError::from)?;
    }
    tx.commit().await?;
    Ok(ids.len())
}

pub async fn freeze_legacy(db: &Db) -> Result<usize, AppError> {
    let mut total = 0;
    for tenant in tenants(db).await? {
        loop {
            let done = batch(db, tenant).await?;
            total += done;
            if done < BATCH {
                break;
            }
        }
    }
    tracing::info!(
        documents = total,
        "frozen totals stored for finalized documents"
    );
    Ok(total)
}

#[cfg(test)]
mod tests {
    use db::TestDb;
    use serde_json::{Value, json};

    use super::*;

    async fn org(db: &Db, slug: &str) -> (Uuid, Uuid) {
        let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql)
            .bind(slug)
            .fetch_one(db.pool())
            .await
            .unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name) \
                   VALUES ($1, 'company', 'Fictional Buyer BV') RETURNING id";
        let client = sqlx::query_scalar(sql).bind(org).fetch_one(db.pool()).await;
        (org, client.unwrap())
    }

    async fn issued_invoice(db: &Db, org: Uuid, client: Uuid) -> Uuid {
        let mut tx = db.pool().begin().await.unwrap();
        let sql = "INSERT INTO documents (organization_id, kind, client_id, locale, \
                   discount_basis_points) VALUES ($1, 'invoice', $2, 'nl', 1000) RETURNING id";
        let id: Uuid = sqlx::query_scalar(sql)
            .bind(org)
            .bind(client)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        let sql = "INSERT INTO document_lines (organization_id, document_id, position, \
                   description, quantity, unit, unit_price, vat_category, vat_basis_points) \
                   VALUES ($1, $2, 1, 'Fictional work', 3, 'piece', 100.00, 'S', 2100), \
                   ($1, $2, 2, 'Fictional book', 2, 'piece', 25.00, 'S', 900)";
        let query = sqlx::query(sql).bind(org).bind(id);
        query.execute(&mut *tx).await.unwrap();
        let frozen = freeze(&mut tx, id).await.unwrap();
        let sql = "UPDATE documents SET status = 'issued', number = 'F-0001', \
                   issue_date = DATE '2026-01-05', seller = '{}'::jsonb, buyer = '{}'::jsonb, \
                   frozen_totals = $2 WHERE id = $1";
        let query = sqlx::query(sql).bind(id).bind(frozen);
        query.execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        id
    }

    async fn bare_invoices(db: &Db, org: Uuid, client: Uuid, count: i64) {
        let sql = "INSERT INTO documents (organization_id, kind, status, client_id, locale, \
                   number, issue_date, seller, buyer) SELECT $1, 'invoice', 'issued', $2, 'nl', \
                   'B-' || n, DATE '2026-01-05', '{}'::jsonb, '{}'::jsonb \
                   FROM generate_series(1, $3) AS n";
        let query = sqlx::query(sql).bind(org).bind(client).bind(count);
        query.execute(db.pool()).await.unwrap();
    }

    async fn stored(db: &Db, id: Uuid) -> Option<Value> {
        let sql = "SELECT frozen_totals FROM documents WHERE id = $1";
        let query = sqlx::query_scalar(sql).bind(id);
        query.fetch_one(db.pool()).await.unwrap()
    }

    async fn unfrozen(db: &Db) -> i64 {
        let sql = "SELECT count(*) FROM documents WHERE status <> 'draft' \
                   AND frozen_totals IS NULL";
        sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
    }

    async fn clear(db: &Db, id: Uuid) {
        let mut conn = db.pool().acquire().await.unwrap();
        let disable = "ALTER TABLE documents DISABLE TRIGGER documents_finalized_guard";
        sqlx::query(disable).execute(&mut *conn).await.unwrap();
        let sql = "UPDATE documents SET frozen_totals = NULL WHERE id = $1";
        sqlx::query(sql).bind(id).execute(&mut *conn).await.unwrap();
        let enable = "ALTER TABLE documents ENABLE TRIGGER documents_finalized_guard";
        sqlx::query(enable).execute(&mut *conn).await.unwrap();
    }

    #[tokio::test]
    async fn r4_legacy_documents_are_frozen_once_in_batches() {
        let test_db = TestDb::create().await.unwrap();
        let db = test_db.db();
        let (alpha, alpha_client) = org(db, "alpha").await;
        let (beta, beta_client) = org(db, "beta").await;
        let invoice = issued_invoice(db, alpha, alpha_client).await;
        let expected = json!({
            "lines_net": "350.00", "allowance_total": "35.00", "tax_exclusive": "315.00",
            "vat_total": "60.75", "payable": "375.75", "optional_net": "0.00",
            "breakdown": [
                { "category": "S", "basis_points": 2100, "lines_net": "300.00",
                  "allowance": "30.00", "taxable": "270.00", "tax": "56.70" },
                { "category": "S", "basis_points": 900, "lines_net": "50.00",
                  "allowance": "5.00", "taxable": "45.00", "tax": "4.05" },
            ],
        });
        assert_eq!(stored(db, invoice).await, Some(expected.clone()));
        clear(db, invoice).await;
        assert_eq!(stored(db, invoice).await, None);
        bare_invoices(db, beta, beta_client, i64::try_from(BATCH).unwrap() + 1).await;
        assert_eq!(unfrozen(db).await, i64::try_from(BATCH).unwrap() + 2);
        let beta = TenantId::from_uuid(beta);
        assert_eq!(batch(db, beta).await.unwrap(), BATCH);
        assert_eq!(unfrozen(db).await, 2);
        assert_eq!(freeze_legacy(db).await.unwrap(), 2);
        assert_eq!(unfrozen(db).await, 0);
        assert_eq!(stored(db, invoice).await, Some(expected));
        assert_eq!(batch(db, beta).await.unwrap(), 0);
        assert_eq!(freeze_legacy(db).await.unwrap(), 0);
        bare_invoices(db, alpha, alpha_client, i64::try_from(BATCH).unwrap()).await;
        assert_eq!(freeze_legacy(db).await.unwrap(), BATCH);
        assert_eq!(unfrozen(db).await, 0);
        let sql = "SELECT count(DISTINCT frozen_totals) FROM documents WHERE number LIKE 'B-%'";
        let shapes: i64 = sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap();
        assert_eq!(shapes, 1);
        assert_eq!(BATCH, 200);
    }
}
