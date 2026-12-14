use std::time::Duration;

use api::account_mail::{Handled, deliver_due};
use config::{DataKey, MailSettings};
use db::Db;
use kernel::AppError;
use mail_transport::{Mailbox, SharedMailer};
use tokio::sync::watch;
use tokio::time::MissedTickBehavior;

pub const INTERVAL: Duration = Duration::from_secs(5);

pub fn polls(settings: &MailSettings) -> bool {
    *settings != MailSettings::Disabled
}

pub struct Outgoing {
    pub key: DataKey,
    pub mailer: SharedMailer,
    pub from: Mailbox,
}

pub async fn round(db: &Db, outgoing: &Outgoing) -> Result<Vec<Handled>, AppError> {
    let mailer = outgoing.mailer.as_ref();
    let handled = deliver_due(db, &outgoing.key, mailer, &outgoing.from).await;
    match &handled {
        Ok(handled) => {
            for mail in handled {
                let outcome = mail.outcome.as_str();
                tracing::info!(id = %mail.id, kind = %mail.kind, outcome, "account mail");
            }
        }
        Err(error) => tracing::warn!(code = error.code().as_str(), "account mail round failed"),
    }
    handled
}

pub async fn run(
    db: Db,
    outgoing: Outgoing,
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
                let _ = round(&db, &outgoing).await;
                rounds += 1;
            }
        }
    }
    tracing::info!(rounds, "account mail poller stopped");
    rounds
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use api::account_mail::queue_password_changed;
    use db::TestDb;
    use kernel::UserId;
    use mail_transport::{MailError, MemoryMailer};
    use tokio::time::timeout;

    use super::*;

    const WAIT: Duration = Duration::from_secs(30);

    fn key() -> DataKey {
        DataKey::new(*b"test-key-test-key-test-key-test!")
    }

    fn outgoing(mailer: Arc<MemoryMailer>) -> Outgoing {
        Outgoing {
            key: key(),
            mailer,
            from: Mailbox::address("noreply@example.com"),
        }
    }

    async fn queued(db: &Db) {
        let sql = "INSERT INTO users (email, display_name) \
                   VALUES ('ann@example.com', 'Ann') RETURNING id";
        let user: sqlx::types::Uuid = sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap();
        let mut tx = db.system_tx().await.unwrap();
        let user = UserId::from_uuid(user);
        queue_password_changed(tx.conn(), &key(), user)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    async fn status(db: &Db) -> String {
        let sql = "SELECT status FROM account_mails";
        sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
    }

    #[test]
    fn r2_only_an_enabled_mail_mode_polls_every_five_seconds() {
        assert_eq!(INTERVAL.as_secs(), 5);
        assert!(!polls(&MailSettings::Disabled));
        let file = MailSettings::File {
            dir: PathBuf::from("mail"),
            from: "noreply@example.com".into(),
        };
        assert!(polls(&file));
    }

    #[tokio::test]
    async fn r2_a_round_sends_due_mail_and_reports_failures() {
        let test_db = TestDb::create().await.unwrap();
        let db = test_db.db();
        queued(db).await;
        let memory = Arc::new(MemoryMailer::new());
        memory.fail(MailError::Permanent(mail_transport::mailer::SMTP_REJECTED));
        let handled = timeout(WAIT, round(db, &outgoing(memory.clone()))).await;
        let handled = handled.unwrap().unwrap();
        assert_eq!(handled.len(), 1);
        assert_eq!(handled[0].kind, "login_alert");
        assert_eq!(status(db).await, "failed");
        assert!(memory.sent().is_empty());
        test_db.drop_db().await.unwrap();
    }

    #[tokio::test]
    async fn r2_the_poller_sends_until_it_is_stopped() {
        let test_db = TestDb::create().await.unwrap();
        let db = test_db.db().clone();
        queued(&db).await;
        let memory = Arc::new(MemoryMailer::new());
        let (stop, stopped) = watch::channel(false);
        let interval = Duration::from_millis(50);
        let poller = tokio::spawn(run(db.clone(), outgoing(memory.clone()), interval, stopped));
        let drained = async {
            while status(&db).await != "sent" {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        timeout(WAIT, drained).await.unwrap();
        let sent = async {
            while memory.sent().is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        timeout(WAIT, sent).await.unwrap();
        assert_eq!(memory.sent().len(), 1);
        stop.send(true).unwrap();
        assert!(timeout(WAIT, poller).await.unwrap().unwrap() >= 1);
        test_db.drop_db().await.unwrap();
    }

    #[tokio::test]
    async fn r2_a_poller_stopped_before_it_starts_never_sends() {
        let test_db = TestDb::create().await.unwrap();
        queued(test_db.db()).await;
        let memory = Arc::new(MemoryMailer::new());
        let (stop, stopped) = watch::channel(false);
        stop.send(true).unwrap();
        let poller = run(
            test_db.db().clone(),
            outgoing(memory.clone()),
            WAIT,
            stopped,
        );
        assert_eq!(timeout(WAIT, poller).await.unwrap(), 0);
        assert!(memory.sent().is_empty());
        test_db.drop_db().await.unwrap();
    }

    #[tokio::test]
    async fn r2_the_poller_stops_when_the_signal_is_gone() {
        let test_db = TestDb::create().await.unwrap();
        let memory = Arc::new(MemoryMailer::new());
        let (stop, stopped) = watch::channel(false);
        drop(stop);
        let poller = run(test_db.db().clone(), outgoing(memory), WAIT, stopped);
        assert!(timeout(WAIT, poller).await.unwrap() <= 1);
        test_db.drop_db().await.unwrap();
    }
}
