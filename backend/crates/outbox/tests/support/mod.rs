use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use config::OutboxSettings;
use db::{Db, TestDb};
use kernel::{AppResult, TenantId};
use outbox::{
    DeliveryReport, Handler, HandlerError, HandlerFuture, OutboxEvent, Registry, deliver,
};
use serde_json::json;
use sqlx::types::Uuid;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::timeout;

pub const WAIT: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub enum Step {
    Entered(Uuid),
    Finished(AppResult<DeliveryReport>),
}

pub type Gate = (mpsc::UnboundedSender<Step>, watch::Receiver<bool>);
pub type Steps = mpsc::UnboundedReceiver<Step>;

pub struct Probe {
    name: &'static str,
    topics: &'static [&'static str],
    script: Mutex<VecDeque<Result<(), HandlerError>>>,
    calls: Mutex<Vec<OutboxEvent>>,
    gate: Option<Gate>,
}

impl Probe {
    pub fn new(name: &'static str, topics: &'static [&'static str]) -> Probe {
        Probe {
            name,
            topics,
            script: Mutex::new(VecDeque::new()),
            calls: Mutex::new(Vec::new()),
            gate: None,
        }
    }

    pub fn scripted(self, results: Vec<Result<(), HandlerError>>) -> Arc<Probe> {
        *self.script.lock().unwrap() = results.into();
        Arc::new(self)
    }

    pub fn gated(self, gate: Gate) -> Arc<Probe> {
        Arc::new(Probe {
            gate: Some(gate),
            ..self
        })
    }

    pub fn calls(&self) -> Vec<OutboxEvent> {
        self.calls.lock().unwrap().clone()
    }
}

impl Handler for Probe {
    fn name(&self) -> &'static str {
        self.name
    }

    fn topics(&self) -> &'static [&'static str] {
        self.topics
    }

    fn handle<'a>(&'a self, event: &'a OutboxEvent) -> HandlerFuture<'a> {
        Box::pin(async move {
            if let Some((entered, open)) = &self.gate {
                entered.send(Step::Entered(event.id)).unwrap();
                let mut open = open.clone();
                timeout(WAIT, open.wait_for(|open| *open))
                    .await
                    .unwrap()
                    .unwrap();
            }
            self.calls.lock().unwrap().push(event.clone());
            self.script.lock().unwrap().pop_front().unwrap_or(Ok(()))
        })
    }
}

pub fn registry(probes: &[&Arc<Probe>]) -> Registry {
    let handlers = probes
        .iter()
        .map(|probe| Arc::clone(*probe) as Arc<dyn Handler>);
    Registry::new(handlers.collect()).unwrap()
}

pub fn settings(max_attempts: u32, lease: Duration) -> OutboxSettings {
    OutboxSettings {
        poll: Duration::from_millis(100),
        max_attempts,
        lease,
        batch: 50,
    }
}

pub fn normal() -> OutboxSettings {
    settings(3, Duration::from_secs(60))
}

pub fn spawn_deliver(
    db: &Db,
    reg: &Registry,
    settings: OutboxSettings,
    gate: &Gate,
) -> JoinHandle<()> {
    let (db, reg, steps) = (db.clone(), reg.clone(), gate.0.clone());
    tokio::spawn(async move {
        let result = deliver(&db, &reg, &settings).await;
        steps.send(Step::Finished(result)).unwrap();
    })
}

pub fn gate() -> (Gate, Steps, watch::Sender<bool>) {
    let (entered, entries) = mpsc::unbounded_channel();
    let (open, opened) = watch::channel(false);
    ((entered, opened), entries, open)
}

async fn next(steps: &mut Steps) -> Step {
    timeout(WAIT, steps.recv()).await.unwrap().unwrap()
}

pub async fn entered(steps: &mut Steps) -> Result<Uuid, Step> {
    match next(steps).await {
        Step::Entered(id) => Ok(id),
        other => Err(other),
    }
}

pub async fn finished(steps: &mut Steps) -> Result<DeliveryReport, Step> {
    loop {
        match next(steps).await {
            Step::Entered(_) => {}
            Step::Finished(Ok(report)) => return Ok(report),
            other => return Err(other),
        }
    }
}

pub type Row = (String, i32, Option<String>, i64);

pub fn row(key: &str, attempts: i32, error: Option<&str>, wait: Duration) -> Row {
    let wait = i64::try_from(wait.as_millis()).unwrap();
    (key.into(), attempts, error.map(String::from), wait)
}

pub fn report(claimed: usize, delivered: usize, retried: usize, dead: usize) -> DeliveryReport {
    DeliveryReport {
        claimed,
        delivered,
        retried,
        dead,
        stale: 0,
    }
}

const WRITE_LOG: [&str; 3] = [
    "CREATE TABLE delivery_writes (id bigserial PRIMARY KEY, event_id uuid NOT NULL, \
     handler text NOT NULL, written_at timestamptz NOT NULL)",
    "CREATE FUNCTION record_delivery_write() RETURNS trigger LANGUAGE plpgsql AS $$ \
     BEGIN INSERT INTO delivery_writes (event_id, handler, written_at) \
     VALUES (NEW.event_id, NEW.handler, now()); RETURN NULL; END $$",
    "CREATE TRIGGER delivery_writes AFTER INSERT OR UPDATE ON outbox_deliveries \
     FOR EACH ROW EXECUTE FUNCTION record_delivery_write()",
];

pub struct World {
    test_db: TestDb,
    pub tenant: TenantId,
}

impl World {
    pub async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        for sql in WRITE_LOG {
            sqlx::query(sql).execute(test_db.db().pool()).await.unwrap();
        }
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Fictional Co', 'fictional') \
                   RETURNING id";
        let id = sqlx::query_scalar(sql)
            .fetch_one(test_db.db().pool())
            .await
            .unwrap();
        World {
            test_db,
            tenant: TenantId::from_uuid(id),
        }
    }

    pub fn db(&self) -> &Db {
        self.test_db.db()
    }

    pub async fn event(&self, topic: &str, n: i64) -> Uuid {
        let sql = "INSERT INTO outbox_events (tenant_id, topic, subject_type, subject_id, payload) \
                   VALUES ($1, $2, 'document', $3, $4) RETURNING id";
        sqlx::query_scalar(sql)
            .bind(self.tenant.as_uuid())
            .bind(topic)
            .bind(Uuid::from_u128(u128::try_from(n).unwrap()))
            .bind(json!({ "n": n }))
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    pub async fn rows(&self) -> Vec<Row> {
        let sql = "SELECT e.topic, d.handler, d.attempts, d.last_error, \
                   d.status || CASE WHEN d.delivered_at IS NULL THEN '' ELSE '+at' END, \
                   (SELECT round(extract(epoch FROM d.available_at - w.written_at) * 1000) \
                   ::bigint FROM delivery_writes w \
                   WHERE w.event_id = d.event_id AND w.handler = d.handler \
                   ORDER BY w.id DESC LIMIT 1) \
                   FROM outbox_deliveries d JOIN outbox_events e ON e.id = d.event_id \
                   ORDER BY e.topic, d.handler";
        let rows: Vec<(String, String, i32, Option<String>, String, i64)> = sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap();
        rows.into_iter()
            .map(|(topic, handler, attempts, error, status, wait)| {
                (format!("{topic}/{handler}/{status}"), attempts, error, wait)
            })
            .collect()
    }

    pub async fn rows_are(&self, expected: &[Row]) {
        assert_eq!(self.rows().await, expected);
    }

    async fn make_pending_available(&self, at: &str) {
        let sql = "UPDATE outbox_deliveries SET available_at = $1::timestamptz \
                   WHERE status = 'pending'";
        sqlx::query(sql)
            .bind(at)
            .execute(self.db().pool())
            .await
            .unwrap();
    }

    pub async fn make_due(&self) {
        self.make_pending_available("-infinity").await;
    }

    pub async fn make_later(&self) {
        self.make_pending_available("infinity").await;
    }

    pub async fn deliver(&self, reg: &Registry, settings: OutboxSettings) -> DeliveryReport {
        let run = deliver(self.db(), reg, &settings);
        timeout(WAIT, run).await.unwrap().unwrap()
    }

    pub async fn tick(&self, reg: &Registry) -> DeliveryReport {
        self.deliver(reg, normal()).await
    }

    pub async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}
