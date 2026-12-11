#![cfg(test)]

use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use commands::SubjectType;
use config::OutboxSettings;
use db::{Db, TestDb};
use kernel::{AppResult, TenantId};
use outbox::backoff::backoff;
use outbox::dispatch::UNKNOWN_HANDLER;
use outbox::{
    DeliveryReport, Handler, HandlerError, HandlerFuture, OutboxEvent, Registry, deliver, route,
};
use serde_json::json;
use sqlx::types::Uuid;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(30);

#[derive(Debug)]
enum Step {
    Entered(Uuid),
    Finished(AppResult<DeliveryReport>),
}

type Gate = (mpsc::UnboundedSender<Step>, watch::Receiver<bool>);
type Steps = mpsc::UnboundedReceiver<Step>;

struct Probe {
    name: &'static str,
    topics: &'static [&'static str],
    script: Mutex<VecDeque<Result<(), HandlerError>>>,
    calls: Mutex<Vec<OutboxEvent>>,
    gate: Option<Gate>,
}

impl Probe {
    fn new(name: &'static str, topics: &'static [&'static str]) -> Probe {
        Probe {
            name,
            topics,
            script: Mutex::new(VecDeque::new()),
            calls: Mutex::new(Vec::new()),
            gate: None,
        }
    }

    fn scripted(self, results: Vec<Result<(), HandlerError>>) -> Arc<Probe> {
        *self.script.lock().unwrap() = results.into();
        Arc::new(self)
    }

    fn gated(self, gate: Gate) -> Arc<Probe> {
        Arc::new(Probe {
            gate: Some(gate),
            ..self
        })
    }

    fn calls(&self) -> Vec<OutboxEvent> {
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

fn registry(probes: &[&Arc<Probe>]) -> Registry {
    let handlers = probes
        .iter()
        .map(|probe| Arc::clone(*probe) as Arc<dyn Handler>);
    Registry::new(handlers.collect()).unwrap()
}

fn settings(max_attempts: u32, lease: Duration) -> OutboxSettings {
    OutboxSettings {
        poll: Duration::from_millis(100),
        max_attempts,
        lease,
        batch: 50,
    }
}

fn spawn_deliver(db: &Db, reg: &Registry, settings: OutboxSettings, gate: &Gate) -> JoinHandle<()> {
    let (db, reg, steps) = (db.clone(), reg.clone(), gate.0.clone());
    tokio::spawn(async move {
        let result = deliver(&db, &reg, &settings).await;
        let _ = steps.send(Step::Finished(result));
    })
}

async fn next(steps: &mut Steps) -> Step {
    timeout(WAIT, steps.recv()).await.unwrap().unwrap()
}

async fn entered(steps: &mut Steps) -> Result<Uuid, Step> {
    match next(steps).await {
        Step::Entered(id) => Ok(id),
        other => Err(other),
    }
}

async fn finished(steps: &mut Steps) -> Result<DeliveryReport, Step> {
    loop {
        match next(steps).await {
            Step::Entered(_) => {}
            Step::Finished(Ok(report)) => return Ok(report),
            other => return Err(other),
        }
    }
}

fn normal() -> OutboxSettings {
    settings(3, Duration::from_secs(60))
}

type Row = (String, i32, Option<String>, bool);

struct World {
    test_db: TestDb,
    tenant: TenantId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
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

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn event(&self, topic: &str, n: i64) -> Uuid {
        let sql = "INSERT INTO outbox_events (tenant_id, topic, subject_type, subject_id, payload) \
                   VALUES ($1, $2, 'document', $3, $4) RETURNING id";
        sqlx::query_scalar(sql)
            .bind(self.tenant.as_uuid())
            .bind(topic)
            .bind(Uuid::from_u128(n as u128))
            .bind(json!({ "n": n }))
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    async fn rows(&self) -> Vec<Row> {
        let sql = "SELECT e.topic, d.handler, d.attempts, d.last_error, \
                   d.status || CASE WHEN d.delivered_at IS NULL THEN '' ELSE '+at' END, \
                   d.available_at <= now() \
                   FROM outbox_deliveries d JOIN outbox_events e ON e.id = d.event_id \
                   ORDER BY e.topic, d.handler";
        let rows: Vec<(String, String, i32, Option<String>, String, bool)> = sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap();
        rows.into_iter()
            .map(|(topic, handler, attempts, error, status, due)| {
                (format!("{topic}/{handler}/{status}"), attempts, error, due)
            })
            .collect()
    }

    async fn rows_are(&self, expected: &[Row]) {
        assert_eq!(self.rows().await, expected);
    }

    async fn clock(&self) -> String {
        let sql = "SELECT clock_timestamp()::text";
        sqlx::query_scalar(sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    async fn make_due(&self) {
        sqlx::query("UPDATE outbox_deliveries SET available_at = now() WHERE status = 'pending'")
            .execute(self.db().pool())
            .await
            .unwrap();
    }

    async fn deliver(&self, reg: &Registry, settings: OutboxSettings) -> DeliveryReport {
        let run = deliver(self.db(), reg, &settings);
        timeout(WAIT, run).await.unwrap().unwrap()
    }

    async fn tick(&self, reg: &Registry) -> DeliveryReport {
        self.deliver(reg, normal()).await
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn row(key: &str, attempts: i32, error: Option<&str>, due: bool) -> Row {
    (key.into(), attempts, error.map(String::from), due)
}

fn report(claimed: usize, delivered: usize, retried: usize, dead: usize) -> DeliveryReport {
    DeliveryReport {
        claimed,
        delivered,
        retried,
        dead,
        stale: 0,
    }
}

#[tokio::test]
async fn r5_routing_with_zero_one_and_two_handlers() {
    let w = World::new().await;
    let one = Arc::new(Probe::new("one", &["b.single", "c.double"]));
    let two = Arc::new(Probe::new("two", &["c.double"]));
    let reg = registry(&[&one, &two]);
    for topic in ["a.none", "b.single", "c.double"] {
        w.event(topic, 1).await;
    }
    assert_eq!(route(w.db(), &reg, 2).await.unwrap(), 2);
    assert_eq!(route(w.db(), &reg, 2).await.unwrap(), 1);
    assert_eq!(route(w.db(), &reg, 2).await.unwrap(), 0);
    let expected = vec![
        row("b.single/one/pending", 0, None, true),
        row("c.double/one/pending", 0, None, true),
        row("c.double/two/pending", 0, None, true),
    ];
    assert_eq!(w.rows().await, expected);
    let unrouted: i64 =
        sqlx::query_scalar("SELECT count(*) FROM outbox_events WHERE routed_at IS NULL")
            .fetch_one(w.db().pool())
            .await
            .unwrap();
    assert_eq!(unrouted, 0);
    w.drop().await;
}

#[tokio::test]
async fn r5_success_marks_the_delivery_delivered_with_the_event() {
    let w = World::new().await;
    let probe = Arc::new(Probe::new("one", &["a.done"]));
    let reg = registry(&[&probe]);
    let id = w.event("a.done", 7).await;
    route(w.db(), &reg, 50).await.unwrap();
    let done = w.tick(&reg).await;
    assert_eq!(done, report(1, 1, 0, 0));
    w.rows_are(&[row("a.done/one/delivered+at", 0, None, true)])
        .await;
    let calls = probe.calls();
    assert_eq!(calls.len(), 1);
    let event = &calls[0];
    assert_eq!((event.id, event.tenant), (id, w.tenant));
    assert_eq!(event.topic, "a.done");
    assert_eq!(
        event.subject,
        Some((SubjectType::Document, Uuid::from_u128(7)))
    );
    assert_eq!(event.payload, json!({ "n": 7 }));
    assert_eq!(event.created_at.len(), "2026-01-02T03:04:05.000006Z".len());
    assert!(event.created_at.ends_with('Z'));
    assert_eq!(w.tick(&reg).await, report(0, 0, 0, 0));
    w.drop().await;
}

#[tokio::test]
async fn r5_retryable_error_backs_off_then_succeeds() {
    let w = World::new().await;
    let busy = HandlerError::Retryable("busy".into());
    let probe = Probe::new("one", &["a.retry"]).scripted(vec![Err(busy)]);
    let reg = registry(&[&probe]);
    let id = w.event("a.retry", 1).await;
    route(w.db(), &reg, 50).await.unwrap();
    let before = w.clock().await;
    assert_eq!(w.tick(&reg).await, report(1, 0, 1, 0));
    let after = w.clock().await;
    w.rows_are(&[row("a.retry/one/pending", 1, Some("busy"), false)])
        .await;
    let delay = backoff(1, id, "one").as_secs_f64();
    let within: bool = sqlx::query_scalar(
        "SELECT available_at BETWEEN $1::timestamptz + make_interval(secs => $3) \
         AND $2::timestamptz + make_interval(secs => $3) FROM outbox_deliveries",
    )
    .bind(&before)
    .bind(&after)
    .bind(delay)
    .fetch_one(w.db().pool())
    .await
    .unwrap();
    assert!(within);
    assert_eq!(w.tick(&reg).await, report(0, 0, 0, 0));
    w.make_due().await;
    assert_eq!(w.tick(&reg).await, report(1, 1, 0, 0));
    w.rows_are(&[row("a.retry/one/delivered+at", 1, None, true)])
        .await;
    w.drop().await;
}

#[tokio::test]
async fn r5_retryable_errors_go_dead_after_max_attempts() {
    let w = World::new().await;
    let busy = || Err(HandlerError::Retryable("busy".into()));
    let probe = Probe::new("one", &["a.dead"]).scripted(vec![busy(), busy(), busy()]);
    let reg = registry(&[&probe]);
    w.event("a.dead", 1).await;
    route(w.db(), &reg, 50).await.unwrap();
    for attempt in 1..=2 {
        assert_eq!(w.tick(&reg).await, report(1, 0, 1, 0));
        let pending = row("a.dead/one/pending", attempt, Some("busy"), false);
        assert_eq!(w.rows().await, [pending]);
        w.make_due().await;
    }
    assert_eq!(w.tick(&reg).await, report(1, 0, 0, 1));
    w.rows_are(&[row("a.dead/one/dead", 3, Some("busy"), true)])
        .await;
    assert_eq!(w.tick(&reg).await, report(0, 0, 0, 0));
    assert_eq!(probe.calls().len(), 3);
    w.drop().await;
}

#[tokio::test]
async fn r5_permanent_error_goes_straight_to_dead() {
    let w = World::new().await;
    let broken = HandlerError::Permanent("x".repeat(600));
    let probe = Probe::new("one", &["a.perm"]).scripted(vec![Err(broken)]);
    let reg = registry(&[&probe]);
    w.event("a.perm", 1).await;
    route(w.db(), &reg, 50).await.unwrap();
    assert_eq!(w.tick(&reg).await, report(1, 0, 0, 1));
    let stored = "x".repeat(500);
    w.rows_are(&[row("a.perm/one/dead", 1, Some(&stored), true)])
        .await;
    w.drop().await;
}

#[tokio::test]
async fn r5_a_delivery_for_an_unregistered_handler_is_dead() {
    let w = World::new().await;
    let probe = Arc::new(Probe::new("gone", &["a.gone"]));
    w.event("a.gone", 1).await;
    route(w.db(), &registry(&[&probe]), 50).await.unwrap();
    let done = w.tick(&Registry::empty()).await;
    assert_eq!(done, report(1, 0, 0, 1));
    w.rows_are(&[row("a.gone/gone/dead", 1, Some(UNKNOWN_HANDLER), true)])
        .await;
    w.drop().await;
}

#[tokio::test]
async fn e2_one_handler_failing_does_not_stop_the_other() {
    let w = World::new().await;
    let fails =
        Probe::new("a", &["x.both"]).scripted(vec![Err(HandlerError::Permanent("no".into()))]);
    let works = Arc::new(Probe::new("b", &["x.both"]));
    let reg = registry(&[&fails, &works]);
    let id = w.event("x.both", 1).await;
    route(w.db(), &reg, 50).await.unwrap();
    assert_eq!(w.tick(&reg).await, report(2, 1, 0, 1));
    let expected = vec![
        row("x.both/a/dead", 1, Some("no"), true),
        row("x.both/b/delivered+at", 0, None, true),
    ];
    assert_eq!(w.rows().await, expected);
    sqlx::query(
        "UPDATE outbox_deliveries SET status = 'pending', attempts = 0, last_error = NULL \
         WHERE event_id = $1 AND handler = 'a'",
    )
    .bind(id)
    .execute(w.db().pool())
    .await
    .unwrap();
    assert_eq!(w.tick(&reg).await, report(1, 1, 0, 0));
    assert_eq!((fails.calls().len(), works.calls().len()), (2, 1));
    w.drop().await;
}

fn gate() -> (Gate, Steps, watch::Sender<bool>) {
    let (entered, entries) = mpsc::unbounded_channel();
    let (open, opened) = watch::channel(false);
    ((entered, opened), entries, open)
}

#[tokio::test]
async fn e3_a_crashed_worker_delivery_is_redelivered_after_the_lease() {
    let w = World::new().await;
    let (hold, mut steps, _open) = gate();
    let stuck = Probe::new("one", &["a.crash"]).gated(hold.clone());
    let id = w.event("a.crash", 1).await;
    let reg = registry(&[&stuck]);
    route(w.db(), &reg, 50).await.unwrap();
    let crashed = spawn_deliver(w.db(), &reg, settings(3, Duration::ZERO), &hold);
    assert_eq!(entered(&mut steps).await.unwrap(), id);
    crashed.abort();
    let joined = timeout(WAIT, crashed).await.unwrap();
    assert!(joined.unwrap_err().is_cancelled());
    let healthy = Arc::new(Probe::new("one", &["a.crash"]));
    let reg = registry(&[&healthy]);
    let expired = settings(3, Duration::ZERO);
    let done = w.deliver(&reg, expired).await;
    assert_eq!(done, report(1, 1, 0, 0));
    assert_eq!(healthy.calls().len(), 1);
    w.rows_are(&[row("a.crash/one/delivered+at", 0, None, true)])
        .await;
    w.drop().await;
}

#[tokio::test]
async fn e3_a_late_finish_after_the_lease_changes_nothing() {
    let w = World::new().await;
    let (hold, mut steps, open) = gate();
    let slow = Probe::new("one", &["a.late"]).gated(hold.clone());
    let slow_reg = registry(&[&slow]);
    w.event("a.late", 1).await;
    route(w.db(), &slow_reg, 50).await.unwrap();
    spawn_deliver(w.db(), &slow_reg, settings(3, Duration::ZERO), &hold);
    entered(&mut steps).await.unwrap();
    let fast =
        Probe::new("one", &["a.late"]).scripted(vec![Err(HandlerError::Permanent("fast".into()))]);
    let (fast_reg, lease) = (registry(&[&fast]), normal());
    let done = w.deliver(&fast_reg, lease).await;
    assert_eq!(done, report(1, 0, 0, 1));
    open.send(true).unwrap();
    let stale = DeliveryReport {
        claimed: 1,
        stale: 1,
        ..DeliveryReport::default()
    };
    assert_eq!(finished(&mut steps).await.unwrap(), stale);
    w.rows_are(&[row("a.late/one/dead", 1, Some("fast"), true)])
        .await;
    w.drop().await;
}

#[tokio::test]
async fn e4_concurrent_dispatchers_never_run_a_delivery_twice() {
    let w = World::new().await;
    let (hold, mut steps, open) = gate();
    let probe = Probe::new("one", &["a.many"]).gated(hold.clone());
    let reg = registry(&[&probe]);
    let mut ids = BTreeSet::new();
    for n in 0..20 {
        ids.insert(w.event("a.many", n).await);
    }
    route(w.db(), &reg, 50).await.unwrap();
    let halves = OutboxSettings {
        batch: 10,
        ..normal()
    };
    for _ in 0..2 {
        spawn_deliver(w.db(), &reg, halves, &hold);
    }
    let first = (
        entered(&mut steps).await.unwrap(),
        entered(&mut steps).await.unwrap(),
    );
    assert_ne!(first.0, first.1);
    assert_eq!(w.tick(&reg).await, report(0, 0, 0, 0));
    open.send(true).unwrap();
    for _ in 0..2 {
        assert_eq!(finished(&mut steps).await.unwrap(), report(10, 10, 0, 0));
    }
    let called: Vec<Uuid> = probe.calls().iter().map(|event| event.id).collect();
    assert_eq!(called.len(), 20);
    assert_eq!(called.into_iter().collect::<BTreeSet<_>>(), ids);
    w.drop().await;
}
