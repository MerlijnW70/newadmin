use std::time::Duration;

use db::{Db, DbError};
use kernel::{AppError, TenantId};
use reminders::{Round, prepare_due};
use sqlx::types::Uuid;
use tokio::sync::watch;
use tokio::time::MissedTickBehavior;

pub const INTERVAL: Duration = Duration::from_secs(60 * 60);

pub async fn tenants(db: &Db) -> Result<Vec<TenantId>, AppError> {
    let mut tx = db.system_tx().await?;
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM organizations ORDER BY id")
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(ids.into_iter().map(TenantId::from_uuid).collect())
}

pub async fn round(db: &Db) -> Result<Vec<(TenantId, Round)>, AppError> {
    let mut done = Vec::new();
    for tenant in tenants(db).await? {
        match prepare_due(db, tenant).await {
            Ok(found) => {
                let (prepared, sent) = (found.prepared.len(), found.sent.len());
                let cancelled = found.cancelled.len();
                tracing::info!(%tenant, prepared, cancelled, sent, "payment reminders");
                done.push((tenant, found));
            }
            Err(error) => {
                tracing::warn!(%tenant, code = error.code().as_str(), "payment reminder round failed");
            }
        }
    }
    Ok(done)
}

pub async fn run(db: Db, interval: Duration, mut stop: watch::Receiver<bool>) -> u64 {
    let mut ticker = tokio::time::interval(interval);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut rounds = 0;
    while !*stop.borrow_and_update() {
        tokio::select! {
            changed = stop.changed() => {
                if changed.is_err() {
                    break;
                }
            }
            _ = ticker.tick() => {
                if let Err(error) = round(&db).await {
                    tracing::warn!(code = error.code().as_str(), "payment reminder tenants unavailable");
                }
                rounds += 1;
            }
        }
    }
    tracing::info!(rounds, "payment reminder scheduler stopped");
    rounds
}

#[cfg(test)]
mod tests {
    use db::TestDb;
    use tokio::time::timeout;

    use super::*;

    const WAIT: Duration = Duration::from_secs(30);

    async fn overdue_invoice(db: &Db, slug: &str) -> Uuid {
        let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql)
            .bind(slug)
            .fetch_one(db.pool())
            .await
            .unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name) \
                   VALUES ($1, 'company', 'Fictional Buyer BV') RETURNING id";
        let client: Uuid = sqlx::query_scalar(sql)
            .bind(org)
            .fetch_one(db.pool())
            .await
            .unwrap();
        let mut tx = db.pool().begin().await.unwrap();
        let sql = "INSERT INTO documents (organization_id, kind, status, client_id, locale, \
                   due_date) VALUES ($1, 'invoice', 'draft', $2, 'nl', \
                   (now() AT TIME ZONE 'Europe/Amsterdam')::date - 10) RETURNING id";
        let id: Uuid = sqlx::query_scalar(sql)
            .bind(org)
            .bind(client)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        let sql = "INSERT INTO document_lines (organization_id, document_id, position, \
                   description, quantity, unit, unit_price, vat_category, vat_basis_points) \
                   VALUES ($1, $2, 1, 'Fictional work', 1, 'piece', 100.00, 'S', 2100)";
        let query = sqlx::query(sql).bind(org).bind(id);
        query.execute(&mut *tx).await.unwrap();
        let frozen = documents::freeze(&mut tx, id).await.unwrap();
        let sql = "UPDATE documents SET status = 'issued', number = 'F-0001', \
                   issue_date = due_date, seller = '{}'::jsonb, buyer = '{}'::jsonb, \
                   frozen_totals = $2 WHERE id = $1";
        let query = sqlx::query(sql).bind(id).bind(frozen);
        query.execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        org
    }

    async fn pending(db: &Db) -> i64 {
        let sql = "SELECT count(*) FROM reminders WHERE status = 'pending'";
        sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
    }

    #[test]
    fn r3_the_scheduler_runs_every_hour() {
        assert_eq!(INTERVAL.as_secs(), 3600);
    }

    #[tokio::test]
    async fn r3_a_round_prepares_reminders_for_every_tenant() {
        let test_db = TestDb::create().await.unwrap();
        let db = test_db.db();
        let mut orgs = vec![
            overdue_invoice(db, "alpha").await,
            overdue_invoice(db, "beta").await,
        ];
        orgs.sort();
        let listed: Vec<Uuid> = tenants(db)
            .await
            .unwrap()
            .iter()
            .map(|t| t.as_uuid())
            .collect();
        assert_eq!(listed, orgs);
        let done = timeout(WAIT, round(db)).await.unwrap().unwrap();
        let handled: Vec<(Uuid, usize)> = done
            .iter()
            .map(|(tenant, found)| (tenant.as_uuid(), found.prepared.len()))
            .collect();
        assert_eq!(handled, [(orgs[0], 1), (orgs[1], 1)]);
        assert_eq!(pending(db).await, 2);
        let again = timeout(WAIT, round(db)).await.unwrap().unwrap();
        assert!(again.iter().all(|(_, found)| found.prepared.is_empty()));
        test_db.drop_db().await.unwrap();
    }

    #[tokio::test]
    async fn r3_the_scheduler_runs_at_startup_until_it_is_stopped() {
        let test_db = TestDb::create().await.unwrap();
        let db = test_db.db().clone();
        overdue_invoice(&db, "alpha").await;
        let (stop, stopped) = watch::channel(false);
        let scheduler = tokio::spawn(run(db.clone(), INTERVAL, stopped));
        let prepared = async {
            while pending(&db).await != 1 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        timeout(WAIT, prepared).await.unwrap();
        stop.send(true).unwrap();
        assert_eq!(timeout(WAIT, scheduler).await.unwrap().unwrap(), 1);
        test_db.drop_db().await.unwrap();
    }

    #[tokio::test]
    async fn r3_a_scheduler_stopped_before_it_starts_prepares_nothing() {
        let test_db = TestDb::create().await.unwrap();
        overdue_invoice(test_db.db(), "alpha").await;
        let (stop, stopped) = watch::channel(false);
        stop.send(true).unwrap();
        let scheduler = run(test_db.db().clone(), WAIT, stopped);
        assert_eq!(timeout(WAIT, scheduler).await.unwrap(), 0);
        assert_eq!(pending(test_db.db()).await, 0);
        test_db.drop_db().await.unwrap();
    }

    #[tokio::test]
    async fn r3_the_scheduler_stops_when_the_signal_is_gone() {
        let test_db = TestDb::create().await.unwrap();
        let (stop, stopped) = watch::channel(false);
        drop(stop);
        let scheduler = run(test_db.db().clone(), WAIT, stopped);
        assert!(timeout(WAIT, scheduler).await.unwrap() <= 1);
        test_db.drop_db().await.unwrap();
    }
}
