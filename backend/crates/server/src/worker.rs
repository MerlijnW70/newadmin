use config::OutboxSettings;
use db::Db;
use kernel::AppResult;
use outbox::{DeliveryReport, Registry, deliver, route};
use tokio::sync::watch;
use tokio::time::MissedTickBehavior;

#[derive(Debug, Clone, PartialEq)]
pub struct Tick {
    pub routed: AppResult<usize>,
    pub delivered: AppResult<DeliveryReport>,
}

pub async fn tick(db: &Db, registry: &Registry, settings: &OutboxSettings) -> Tick {
    let routed = route(db, registry, settings.batch).await;
    if let Err(error) = &routed {
        tracing::error!(error = %error, "outbox routing failed");
    }
    let delivered = deliver(db, registry, settings).await;
    if let Err(error) = &delivered {
        tracing::error!(error = %error, "outbox delivery failed");
    }
    Tick { routed, delivered }
}

pub async fn run(
    db: Db,
    registry: Registry,
    settings: OutboxSettings,
    mut stop: watch::Receiver<bool>,
) -> u64 {
    let mut ticker = tokio::time::interval(settings.poll);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut ticks = 0;
    while !*stop.borrow_and_update() {
        tokio::select! {
            changed = stop.changed() => {
                if changed.is_err() {
                    break;
                }
            }
            _ = ticker.tick() => {
                tick(&db, &registry, &settings).await;
                ticks += 1;
            }
        }
    }
    tracing::info!(ticks, "outbox worker stopped");
    ticks
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use db::TestDb;
    use outbox::{Handler, HandlerFuture, OutboxEvent};
    use sqlx::types::Uuid;
    use tokio::sync::mpsc;
    use tokio::time::timeout;

    use super::*;

    const WAIT: Duration = Duration::from_secs(30);

    struct Seen(mpsc::UnboundedSender<Uuid>);

    impl Handler for Seen {
        fn name(&self) -> &'static str {
            "seen"
        }

        fn topics(&self) -> &'static [&'static str] {
            &["probe.ran"]
        }

        fn handle<'a>(&'a self, event: &'a OutboxEvent) -> HandlerFuture<'a> {
            Box::pin(async move {
                self.0.send(event.id).unwrap();
                Ok(())
            })
        }
    }

    fn settings() -> OutboxSettings {
        OutboxSettings {
            poll: Duration::from_millis(100),
            max_attempts: 3,
            lease: Duration::from_secs(60),
            batch: 10,
        }
    }

    async fn event(db: &Db) -> Uuid {
        let sql = "WITH o AS (INSERT INTO organizations (name, slug) \
                   VALUES ('Fictional Co', 'fictional') RETURNING id) \
                   INSERT INTO outbox_events (tenant_id, topic, payload) \
                   SELECT id, 'probe.ran', '{}' FROM o RETURNING id";
        sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
    }

    #[tokio::test]
    async fn the_worker_routes_and_delivers_until_it_is_stopped() {
        let test_db = TestDb::create().await.unwrap();
        let db = test_db.db().clone();
        let id = event(&db).await;
        let (seen, mut calls) = mpsc::unbounded_channel();
        let registry = Registry::new(vec![Arc::new(Seen(seen))]).unwrap();
        let (stop, stopped) = watch::channel(false);
        let worker = tokio::spawn(run(db.clone(), registry, settings(), stopped));
        assert_eq!(timeout(WAIT, calls.recv()).await.unwrap(), Some(id));
        stop.send(true).unwrap();
        assert!(timeout(WAIT, worker).await.unwrap().unwrap() >= 1);
        let status: String = sqlx::query_scalar("SELECT status FROM outbox_deliveries")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(status, "delivered");
        test_db.drop_db().await.unwrap();
    }

    #[tokio::test]
    async fn a_worker_stopped_before_it_starts_never_ticks() {
        let test_db = TestDb::create().await.unwrap();
        let (stop, stopped) = watch::channel(false);
        stop.send(true).unwrap();
        let worker = run(test_db.db().clone(), Registry::empty(), settings(), stopped);
        let ticks = timeout(WAIT, worker).await.unwrap();
        assert_eq!(ticks, 0);
        test_db.drop_db().await.unwrap();
    }

    #[tokio::test]
    async fn the_worker_stops_when_the_signal_is_gone() {
        let test_db = TestDb::create().await.unwrap();
        let (stop, stopped) = watch::channel(false);
        drop(stop);
        let worker = run(test_db.db().clone(), Registry::empty(), settings(), stopped);
        let ticks = timeout(WAIT, worker).await.unwrap();
        assert!(ticks <= 1);
        test_db.drop_db().await.unwrap();
    }

    #[tokio::test]
    async fn a_failing_tick_reports_its_errors_and_the_next_one_recovers() {
        let test_db = TestDb::create().await.unwrap();
        let db = test_db.db();
        let rename = |from: &str, to: &str| format!("ALTER TABLE {from} RENAME TO {to}");
        let broken = rename("outbox_deliveries", "outbox_deliveries_away");
        sqlx::query(&broken).execute(db.pool()).await.unwrap();
        event(db).await;
        let failed = timeout(WAIT, tick(db, &Registry::empty(), &settings())).await;
        let failed = failed.unwrap();
        assert!(
            failed.routed.is_err() && failed.delivered.is_err(),
            "{failed:?}"
        );
        let fixed = rename("outbox_deliveries_away", "outbox_deliveries");
        sqlx::query(&fixed).execute(db.pool()).await.unwrap();
        let recovered = timeout(WAIT, tick(db, &Registry::empty(), &settings())).await;
        let recovered = recovered.unwrap();
        let expected = Tick {
            routed: Ok(1),
            delivered: Ok(DeliveryReport::default()),
        };
        assert_eq!(recovered, expected);
        test_db.drop_db().await.unwrap();
    }
}
