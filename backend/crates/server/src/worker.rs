use std::time::Duration;

use agents::prune_rate;
use config::OutboxSettings;
use db::Db;
use kernel::AppResult;
use outbox::{DeliveryReport, Registry, deliver, route};
use tokio::sync::watch;
use tokio::time::{Instant, MissedTickBehavior};

pub const PRUNE_INTERVAL: Duration = Duration::from_secs(3600);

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

pub fn prune_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|last| now.duration_since(last) >= PRUNE_INTERVAL)
}

pub async fn prune(db: &Db, last: Option<Instant>, now: Instant) -> Option<Instant> {
    if !prune_due(last, now) {
        return last;
    }
    if let Err(error) = prune_rate(db).await {
        tracing::error!(error = %error, "agent rate pruning failed");
    }
    Some(now)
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
    let mut pruned = None;
    while !*stop.borrow_and_update() {
        tokio::select! {
            changed = stop.changed() => {
                if changed.is_err() {
                    break;
                }
            }
            _ = ticker.tick() => {
                tick(&db, &registry, &settings).await;
                pruned = prune(&db, pruned, Instant::now()).await;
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

    async fn status(db: &Db) -> String {
        let sql = "SELECT coalesce(max(status), '') FROM outbox_deliveries";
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
        let delivered = async {
            while status(&db).await != "delivered" {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        timeout(WAIT, delivered).await.unwrap();
        assert_eq!(status(&db).await, "delivered");
        stop.send(true).unwrap();
        assert!(timeout(WAIT, worker).await.unwrap().unwrap() >= 1);
        test_db.drop_db().await.unwrap();
    }

    async fn rate_windows(db: &Db) -> i64 {
        let sql = "SELECT count(*) FROM agent_rate";
        sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
    }

    async fn old_rate_window(db: &Db) {
        let sql = "WITH o AS (INSERT INTO organizations (name, slug) \
                   VALUES ('Rate Co', 'rate-co') RETURNING id), \
                   u AS (INSERT INTO users (email, display_name) \
                   VALUES ('rate.owner@example.com', 'Rate Owner') RETURNING id), \
                   g AS (INSERT INTO agent_grants (tenant_id, user_id, kind, name, scopes, expires_at) \
                   SELECT o.id, u.id, 'personal', 'Fictional agent', ARRAY['tools:read'], \
                   now() + interval '30 days' FROM o, u RETURNING id) \
                   INSERT INTO agent_rate (grant_id, window_start, count) \
                   SELECT id, date_trunc('minute', now()) - make_interval(hours => h), 1 \
                   FROM g, (VALUES (25), (1)) AS ages (h)";
        sqlx::query(sql).execute(db.pool()).await.unwrap();
    }

    #[test]
    fn pruning_is_due_first_and_then_once_an_hour() {
        let base = Instant::now();
        assert_eq!(PRUNE_INTERVAL, Duration::from_secs(3600));
        assert!(prune_due(None, base));
        assert!(!prune_due(Some(base), base));
        let almost = base + PRUNE_INTERVAL - Duration::from_millis(1);
        assert!(!prune_due(Some(base), almost));
        assert!(prune_due(Some(base), base + PRUNE_INTERVAL));
        assert!(prune_due(Some(base), base + PRUNE_INTERVAL * 2));
    }

    #[tokio::test]
    async fn prune_deletes_old_rate_windows_only_when_due() {
        let test_db = TestDb::create().await.unwrap();
        let db = test_db.db();
        old_rate_window(db).await;
        let base = Instant::now();
        let later = base + Duration::from_secs(60);
        assert_eq!(prune(db, Some(base), later).await, Some(base));
        assert_eq!(rate_windows(db).await, 2);
        assert_eq!(prune(db, None, later).await, Some(later));
        assert_eq!(rate_windows(db).await, 1);
        let due = base + PRUNE_INTERVAL;
        assert_eq!(prune(db, Some(base), due).await, Some(due));
        test_db.drop_db().await.unwrap();
    }

    #[tokio::test]
    async fn a_failing_prune_is_reported_and_still_waits_an_hour() {
        let test_db = TestDb::create().await.unwrap();
        let db = test_db.db();
        sqlx::query("DROP TABLE agent_rate")
            .execute(db.pool())
            .await
            .unwrap();
        let now = Instant::now();
        assert_eq!(prune(db, None, now).await, Some(now));
        test_db.drop_db().await.unwrap();
    }

    #[tokio::test]
    async fn the_worker_prunes_old_rate_windows() {
        let test_db = TestDb::create().await.unwrap();
        let db = test_db.db().clone();
        old_rate_window(&db).await;
        let (stop, stopped) = watch::channel(false);
        let worker = tokio::spawn(run(db.clone(), Registry::empty(), settings(), stopped));
        let pruned = async {
            while rate_windows(&db).await != 1 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        timeout(WAIT, pruned).await.unwrap();
        stop.send(true).unwrap();
        assert!(timeout(WAIT, worker).await.unwrap().unwrap() >= 1);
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
