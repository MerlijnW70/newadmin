use std::time::Duration;

use config::PeppolSettings;
use db::Db;
use peppol::{ApError, Handled, SharedAccessPoint, poll_once};
use tokio::sync::watch;
use tokio::time::MissedTickBehavior;

pub const BATCH: usize = 50;

pub fn polls(settings: &PeppolSettings) -> bool {
    *settings != PeppolSettings::Disabled
}

pub async fn round(db: &Db, access_point: &SharedAccessPoint) -> Result<Vec<Handled>, ApError> {
    let polled = poll_once(db, access_point.as_ref(), BATCH).await;
    if let Err(error) = &polled {
        tracing::warn!(error = ?error, "peppol inbound fetch failed");
    }
    polled
}

pub async fn run(
    db: Db,
    access_point: SharedAccessPoint,
    interval: Duration,
    mut stop: watch::Receiver<bool>,
) -> u64 {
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
                let _ = round(&db, &access_point).await;
                rounds += 1;
            }
        }
    }
    tracing::info!(rounds, "peppol inbound poller stopped");
    rounds
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use db::TestDb;
    use peppol::{InboundMessage, MemoryAccessPoint, Outcome};
    use tokio::time::timeout;

    use super::*;
    use peppol::routing::UNREADABLE;

    const WAIT: Duration = Duration::from_secs(30);

    fn message(id: &str) -> InboundMessage {
        InboundMessage {
            message_id: id.into(),
            ubl: "<!DOCTYPE x><x/>".into(),
        }
    }

    async fn unroutable(db: &Db) -> i64 {
        let sql = "SELECT count(*) FROM peppol_unroutable";
        sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
    }

    #[test]
    fn r6_only_an_enabled_mode_polls() {
        assert_eq!(BATCH, 50);
        assert!(!polls(&PeppolSettings::Disabled));
        assert!(polls(&PeppolSettings::File(PathBuf::from("inbound"))));
    }

    #[tokio::test]
    async fn r6_a_round_handles_messages_and_reports_fetch_failures() {
        let test_db = TestDb::create().await.unwrap();
        let memory = Arc::new(MemoryAccessPoint::new());
        let access_point: SharedAccessPoint = memory.clone();
        for id in 0..BATCH + 1 {
            memory.receive(message(&format!("m{id:03}.xml")));
        }
        let handled = timeout(WAIT, round(test_db.db(), &access_point)).await;
        let handled = handled.unwrap().unwrap();
        assert_eq!(handled.len(), BATCH);
        assert_eq!(handled[0].outcome, Outcome::Unroutable(UNREADABLE));
        assert_eq!(memory.pending().len(), 1);
        let failure = ApError::Retryable(peppol::file_ap::FILE_IO_FAILED);
        memory.fail_fetch(failure.clone());
        let failed = timeout(WAIT, round(test_db.db(), &access_point)).await;
        assert_eq!(failed.unwrap(), Err(failure));
        test_db.drop_db().await.unwrap();
    }

    #[tokio::test]
    async fn r6_the_poller_runs_until_it_is_stopped() {
        let test_db = TestDb::create().await.unwrap();
        let db = test_db.db().clone();
        let memory = Arc::new(MemoryAccessPoint::new());
        memory.receive(message("first.xml"));
        let (stop, stopped) = watch::channel(false);
        let interval = Duration::from_millis(50);
        let poller = tokio::spawn(run(db.clone(), memory.clone(), interval, stopped));
        let drained = async {
            while unroutable(&db).await != 1 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        timeout(WAIT, drained).await.unwrap();
        let acked = async {
            while memory.acked().is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        timeout(WAIT, acked).await.unwrap();
        assert_eq!(memory.acked(), ["first.xml"]);
        stop.send(true).unwrap();
        assert!(timeout(WAIT, poller).await.unwrap().unwrap() >= 1);
        test_db.drop_db().await.unwrap();
    }

    #[tokio::test]
    async fn r6_a_poller_stopped_before_it_starts_never_polls() {
        let test_db = TestDb::create().await.unwrap();
        let memory = Arc::new(MemoryAccessPoint::new());
        memory.receive(message("never.xml"));
        let (stop, stopped) = watch::channel(false);
        stop.send(true).unwrap();
        let poller = run(test_db.db().clone(), memory.clone(), WAIT, stopped);
        assert_eq!(timeout(WAIT, poller).await.unwrap(), 0);
        assert_eq!(memory.acked(), Vec::<String>::new());
        test_db.drop_db().await.unwrap();
    }

    #[tokio::test]
    async fn r6_the_poller_stops_when_the_signal_is_gone() {
        let test_db = TestDb::create().await.unwrap();
        let memory = Arc::new(MemoryAccessPoint::new());
        let (stop, stopped) = watch::channel(false);
        drop(stop);
        let poller = run(test_db.db().clone(), memory, WAIT, stopped);
        assert!(timeout(WAIT, poller).await.unwrap() <= 1);
        test_db.drop_db().await.unwrap();
    }
}
