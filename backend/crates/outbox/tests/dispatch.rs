#![cfg(test)]

mod support;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use commands::SubjectType;
use config::OutboxSettings;
use outbox::backoff::backoff;
use outbox::dispatch::UNKNOWN_HANDLER;
use outbox::{DeliveryReport, HandlerError, Registry, route};
use serde_json::json;
use sqlx::types::Uuid;
use tokio::time::timeout;

use support::{
    Probe, WAIT, World, entered, finished, gate, normal, registry, report, row, settings,
    spawn_deliver,
};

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
        row("b.single/one/pending", 0, None, Duration::ZERO),
        row("c.double/one/pending", 0, None, Duration::ZERO),
        row("c.double/two/pending", 0, None, Duration::ZERO),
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
    w.make_due().await;
    let done = w.tick(&reg).await;
    assert_eq!(done, report(1, 1, 0, 0));
    w.rows_are(&[row("a.done/one/delivered+at", 0, None, Duration::ZERO)])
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
    w.make_due().await;
    assert_eq!(w.tick(&reg).await, report(1, 0, 1, 0));
    let delay = backoff(1, id, "one");
    w.rows_are(&[row("a.retry/one/pending", 1, Some("busy"), delay)])
        .await;
    w.make_later().await;
    assert_eq!(w.tick(&reg).await, report(0, 0, 0, 0));
    w.make_due().await;
    assert_eq!(w.tick(&reg).await, report(1, 1, 0, 0));
    w.rows_are(&[row("a.retry/one/delivered+at", 1, None, Duration::ZERO)])
        .await;
    w.drop().await;
}

#[tokio::test]
async fn r5_retryable_errors_go_dead_after_max_attempts() {
    let w = World::new().await;
    let busy = || Err(HandlerError::Retryable("busy".into()));
    let probe = Probe::new("one", &["a.dead"]).scripted(vec![busy(), busy(), busy()]);
    let reg = registry(&[&probe]);
    let id = w.event("a.dead", 1).await;
    route(w.db(), &reg, 50).await.unwrap();
    for attempt in 1..=2_i32 {
        w.make_due().await;
        assert_eq!(w.tick(&reg).await, report(1, 0, 1, 0));
        let delay = backoff(attempt.unsigned_abs(), id, "one");
        let pending = row("a.dead/one/pending", attempt, Some("busy"), delay);
        assert_eq!(w.rows().await, [pending]);
    }
    w.make_due().await;
    assert_eq!(w.tick(&reg).await, report(1, 0, 0, 1));
    w.rows_are(&[row("a.dead/one/dead", 3, Some("busy"), Duration::ZERO)])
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
    w.make_due().await;
    assert_eq!(w.tick(&reg).await, report(1, 0, 0, 1));
    let stored = "x".repeat(500);
    w.rows_are(&[row("a.perm/one/dead", 1, Some(&stored), Duration::ZERO)])
        .await;
    w.drop().await;
}

#[tokio::test]
async fn r5_a_delivery_for_an_unregistered_handler_is_dead() {
    let w = World::new().await;
    let probe = Arc::new(Probe::new("gone", &["a.gone"]));
    w.event("a.gone", 1).await;
    route(w.db(), &registry(&[&probe]), 50).await.unwrap();
    w.make_due().await;
    let done = w.tick(&Registry::empty()).await;
    assert_eq!(done, report(1, 0, 0, 1));
    let dead = row("a.gone/gone/dead", 1, Some(UNKNOWN_HANDLER), Duration::ZERO);
    w.rows_are(&[dead]).await;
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
    w.make_due().await;
    assert_eq!(w.tick(&reg).await, report(2, 1, 0, 1));
    let expected = vec![
        row("x.both/a/dead", 1, Some("no"), Duration::ZERO),
        row("x.both/b/delivered+at", 0, None, Duration::ZERO),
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
    w.make_due().await;
    assert_eq!(w.tick(&reg).await, report(1, 1, 0, 0));
    assert_eq!((fails.calls().len(), works.calls().len()), (2, 1));
    w.drop().await;
}

#[tokio::test]
async fn e3_a_crashed_worker_delivery_is_redelivered_after_the_lease() {
    let w = World::new().await;
    let (hold, mut steps, _open) = gate();
    let stuck = Probe::new("one", &["a.crash"]).gated(hold.clone());
    let id = w.event("a.crash", 1).await;
    let reg = registry(&[&stuck]);
    route(w.db(), &reg, 50).await.unwrap();
    w.make_due().await;
    let crashed = spawn_deliver(w.db(), &reg, settings(3, Duration::ZERO), &hold);
    assert_eq!(entered(&mut steps).await.unwrap(), id);
    crashed.abort();
    let joined = timeout(WAIT, crashed).await.unwrap();
    assert!(joined.unwrap_err().is_cancelled());
    let healthy = Arc::new(Probe::new("one", &["a.crash"]));
    let reg = registry(&[&healthy]);
    let expired = settings(3, Duration::ZERO);
    w.make_due().await;
    let done = w.deliver(&reg, expired).await;
    assert_eq!(done, report(1, 1, 0, 0));
    assert_eq!(healthy.calls().len(), 1);
    w.rows_are(&[row("a.crash/one/delivered+at", 0, None, Duration::ZERO)])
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
    w.make_due().await;
    spawn_deliver(w.db(), &slow_reg, settings(3, Duration::ZERO), &hold);
    entered(&mut steps).await.unwrap();
    let fast =
        Probe::new("one", &["a.late"]).scripted(vec![Err(HandlerError::Permanent("fast".into()))]);
    let (fast_reg, lease) = (registry(&[&fast]), normal());
    w.make_due().await;
    let done = w.deliver(&fast_reg, lease).await;
    assert_eq!(done, report(1, 0, 0, 1));
    open.send(true).unwrap();
    let stale = DeliveryReport {
        claimed: 1,
        stale: 1,
        ..DeliveryReport::default()
    };
    assert_eq!(finished(&mut steps).await.unwrap(), stale);
    w.rows_are(&[row("a.late/one/dead", 1, Some("fast"), Duration::ZERO)])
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
    w.make_due().await;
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
