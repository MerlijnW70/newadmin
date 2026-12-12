#![cfg(test)]

pub mod support;

use commands::topics::REMINDER_PREPARED;
use kernel::MembershipRole as R;
use reminders::schedule::{History, PAGE, next_level};
use reminders::{DismissReminder, Round, SendReminder, prepare_due, send_reminder};
use serde_json::{Value, json};
use support::World;
use uuid::Uuid;

fn history(handled: i32, pending: bool, since_sent: Option<i32>) -> History {
    History {
        handled,
        pending,
        since_sent,
    }
}

async fn round(w: &World) -> Round {
    prepare_due(w.db(), w.org).await.unwrap()
}

async fn dismiss(w: &World, id: Uuid) {
    w.run(DismissReminder { reminder_id: id }).await.unwrap();
}

async fn send(w: &World, id: Uuid) {
    let actor = (w.actor(kernel::ActorKind::Human), w.org, R::Owner);
    let input = SendReminder { reminder_id: id };
    send_reminder(w.db(), actor, Default::default(), input, false)
        .await
        .unwrap();
}

fn pending(level: i32) -> (i32, String) {
    (level, "pending".into())
}

#[tokio::test]
async fn r3_next_level_follows_the_policy() {
    let w = World::new().await;
    let policy = w.policy().await;
    assert_eq!(PAGE, 200);
    assert_eq!(next_level(&policy, &history(0, false, None), 6), None);
    assert_eq!(next_level(&policy, &history(0, false, None), 7), Some(1));
    assert_eq!(next_level(&policy, &history(0, false, None), 400), Some(1));
    assert_eq!(next_level(&policy, &history(0, true, None), 400), None);
    assert_eq!(next_level(&policy, &history(1, false, None), 20), None);
    assert_eq!(next_level(&policy, &history(1, false, None), 21), Some(2));
    assert_eq!(next_level(&policy, &history(2, false, None), 34), None);
    assert_eq!(next_level(&policy, &history(2, false, None), 35), Some(3));
    assert_eq!(next_level(&policy, &history(3, false, None), 400), None);
    assert_eq!(next_level(&policy, &history(1, false, Some(6)), 30), None);
    assert_eq!(
        next_level(&policy, &history(1, false, Some(7)), 30),
        Some(2)
    );
    let disabled = w.set_policy(|input| input.enabled = false).await;
    assert_eq!(next_level(&disabled, &history(0, false, None), 400), None);
    w.drop().await;
}

#[tokio::test]
async fn r3_thresholds_per_level_without_skipping() {
    let w = World::new().await;
    let late = w.overdue(w.company, 40).await;
    let twenty = w.overdue(w.company, 20).await;
    let seven = w.overdue(w.company, 7).await;
    let six = w.overdue(w.company, 6).await;
    let first = round(&w).await;
    assert_eq!(first.prepared.len(), 3);
    assert_eq!(first.cancelled, Vec::<Uuid>::new());
    assert_eq!(first.sent, Vec::<Uuid>::new());
    for document in [&late, &twenty, &seven] {
        assert_eq!(w.rows(document.id).await, [pending(1)]);
    }
    assert_eq!(w.rows(six.id).await, []);
    let sql = "SELECT outstanding_cents, days_overdue FROM reminders WHERE document_id = $1";
    let stored: (i64, i32) = sqlx::query_as(sql)
        .bind(late.id)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(stored, (9680, 40));
    for id in &first.prepared {
        dismiss(&w, *id).await;
    }
    let second = round(&w).await;
    assert_eq!(second.prepared.len(), 1);
    assert_eq!(w.rows(late.id).await[1], pending(2));
    assert_eq!(w.rows(twenty.id).await.len(), 1);
    dismiss(&w, second.prepared[0]).await;
    let third = round(&w).await;
    assert_eq!(w.rows(late.id).await[2], pending(3));
    dismiss(&w, third.prepared[0]).await;
    assert_eq!(round(&w).await, Round::default());
    w.drop().await;
}

#[tokio::test]
async fn r3_min_gap_days_after_a_sent_reminder() {
    let w = World::new().await;
    let late = w.overdue(w.company, 30).await;
    let prepared = round(&w).await.prepared;
    send(&w, prepared[0]).await;
    assert_eq!(round(&w).await.prepared, Vec::<Uuid>::new());
    w.sent_days_ago(prepared[0], 6).await;
    assert_eq!(round(&w).await.prepared, Vec::<Uuid>::new());
    w.sent_days_ago(prepared[0], 7).await;
    assert_eq!(round(&w).await.prepared.len(), 1);
    let rows = w.rows(late.id).await;
    assert_eq!(rows, [(1, "sent".into()), pending(2)]);
    w.drop().await;
}

#[tokio::test]
async fn e2_repeated_rounds_prepare_one_pending_per_invoice() {
    let w = World::new().await;
    let late = w.overdue(w.company, 50).await;
    assert_eq!(round(&w).await.prepared.len(), 1);
    assert_eq!(round(&w).await, Round::default());
    assert_eq!(w.rows(late.id).await, [pending(1)]);
    let sql = "INSERT INTO reminders (tenant_id, document_id, level, outstanding_cents, \
               days_overdue) SELECT tenant_id, document_id, 2, 100, 30 FROM reminders";
    let duplicate = sqlx::query(sql).execute(w.db().pool()).await;
    assert!(duplicate.is_err());
    let sql = "INSERT INTO reminders (tenant_id, document_id, level, outstanding_cents, \
               days_overdue, status, decided_at) \
               SELECT tenant_id, document_id, 1, 100, 30, 'dismissed', now() FROM reminders";
    let again = sqlx::query(sql).execute(w.db().pool()).await;
    assert!(again.is_err());
    w.drop().await;
}

#[tokio::test]
async fn r3_prepared_reminders_emit_an_event() {
    let w = World::new().await;
    let late = w.overdue(w.company, 9).await;
    let prepared = round(&w).await.prepared;
    let sql = "SELECT topic, subject_type, subject_id, payload FROM outbox_events \
               WHERE topic LIKE 'reminder.%'";
    let events: Vec<(String, String, Uuid, Value)> =
        sqlx::query_as(sql).fetch_all(w.db().pool()).await.unwrap();
    let payload = json!({ "reminder_id": prepared[0], "document_id": late.id, "level": 1 });
    let expected = (
        REMINDER_PREPARED.into(),
        "document".into(),
        late.id,
        payload,
    );
    assert_eq!(events, [expected]);
    w.drop().await;
}

#[tokio::test]
async fn r3_e1_payment_and_full_credit_cancel_pending_reminders() {
    let w = World::new().await;
    let paid = w.overdue(w.company, 12).await;
    let partial = w.overdue(w.company, 11).await;
    let credited = w.overdue(w.company, 10).await;
    let kept = w.overdue(w.company, 9).await;
    assert_eq!(round(&w).await.prepared.len(), 4);
    w.pay(&paid, "96.80").await;
    w.pay(&partial, "50.00").await;
    w.credit(&credited).await;
    let next = round(&w).await;
    assert_eq!(next.prepared, Vec::<Uuid>::new());
    assert_eq!(next.cancelled.len(), 2);
    assert_eq!(w.rows(paid.id).await, [(1, "cancelled".into())]);
    assert_eq!(w.rows(credited.id).await, [(1, "cancelled".into())]);
    assert_eq!(w.rows(partial.id).await, [pending(1)]);
    assert_eq!(w.rows(kept.id).await, [pending(1)]);
    let sql = "SELECT count(*) FROM reminders WHERE status = 'cancelled' \
               AND decided_at IS NOT NULL AND decided_by IS NULL";
    assert_eq!(w.count(sql).await, 2);
    let sql = "SELECT outstanding_cents FROM reminders WHERE document_id = $1";
    let at_preparation: i64 = sqlx::query_scalar(sql)
        .bind(partial.id)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(at_preparation, 9680);
    w.drop().await;
}

#[tokio::test]
async fn r3_imported_invoices_get_reminders() {
    let w = World::new().await;
    let imported = w.imported("OUD-0001", 10).await;
    let prepared = round(&w).await.prepared;
    assert_eq!(prepared.len(), 1);
    let sql = "SELECT outstanding_cents, days_overdue FROM reminders WHERE document_id = $1";
    let stored: (i64, i32) = sqlx::query_as(sql)
        .bind(imported)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(stored, (6050, 10));
    w.drop().await;
}

#[tokio::test]
async fn r3_rounds_are_isolated_per_tenant() {
    let w = World::new().await;
    let own = w.overdue(w.company, 8).await;
    let foreign = w.overdue_in(w.other, w.stranger, 8).await;
    assert_eq!(round(&w).await.prepared.len(), 1);
    assert_eq!(w.rows(own.id).await, [pending(1)]);
    assert_eq!(w.rows(foreign.id).await, []);
    let theirs = prepare_due(w.db(), w.other).await.unwrap();
    assert_eq!(theirs.prepared.len(), 1);
    assert_eq!(theirs.cancelled, Vec::<Uuid>::new());
    assert_eq!(w.rows(own.id).await, [pending(1)]);
    assert_eq!(w.rows(foreign.id).await, [pending(1)]);
    let sql = "SELECT count(*) FROM reminder_policies";
    assert_eq!(w.count(sql).await, 2);
    w.drop().await;
}

#[tokio::test]
async fn r3_a_disabled_policy_prepares_nothing() {
    let w = World::new().await;
    w.set_policy(|input| input.enabled = false).await;
    let late = w.overdue(w.company, 60).await;
    assert_eq!(round(&w).await, Round::default());
    assert_eq!(w.rows(late.id).await, []);
    w.drop().await;
}

#[tokio::test]
async fn e3_raising_thresholds_keeps_pending_reminders() {
    let w = World::new().await;
    let late = w.overdue(w.company, 8).await;
    round(&w).await;
    w.set_policy(|input| {
        input.level1_days = 30;
        input.level2_days = 40;
        input.level3_days = 50;
    })
    .await;
    assert_eq!(round(&w).await, Round::default());
    assert_eq!(w.rows(late.id).await, [pending(1)]);
    w.drop().await;
}

#[tokio::test]
async fn r3_auto_send_sends_new_reminders_as_the_recorded_user() {
    let w = World::new().await;
    let late = w.overdue(w.company, 8).await;
    w.set_policy(|input| input.auto_send = true).await;
    let done = round(&w).await;
    assert_eq!(done.sent, done.prepared);
    assert_eq!(done.sent.len(), 1);
    assert_eq!(w.rows(late.id).await, [(1, "sent".into())]);
    let sql = "SELECT actor_user_id, actor_kind, input->'input'->'auto_send' FROM audit_log \
               WHERE command = 'reminders.send'";
    let audit: (Uuid, String, Value) = sqlx::query_as(sql).fetch_one(w.db().pool()).await.unwrap();
    assert_eq!(audit, (w.user.as_uuid(), "human".into(), json!(true)));
    let sql = "SELECT count(*) FROM mail_messages WHERE status = 'queued'";
    assert_eq!(w.count(sql).await, 1);
    w.drop().await;
}

async fn member(w: &World, role: Option<&str>) {
    let sql = "DELETE FROM memberships WHERE user_id = $1";
    let query = sqlx::query(sql).bind(w.user.as_uuid());
    query.execute(w.db().pool()).await.unwrap();
    if let Some(role) = role {
        let sql = "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, $3)";
        let query = sqlx::query(sql)
            .bind(w.org.as_uuid())
            .bind(w.user.as_uuid());
        query.bind(role).execute(w.db().pool()).await.unwrap();
    }
}

#[tokio::test]
async fn r3_auto_send_only_for_a_current_owner_or_admin() {
    let w = World::new().await;
    w.set_policy(|input| input.auto_send = true).await;
    let cases = [
        (None, false),
        (Some("member"), false),
        (Some("admin"), true),
    ];
    let mut held = Vec::new();
    for (role, sends) in cases {
        member(&w, role).await;
        let invoice = w.overdue(w.company, 8).await;
        let done = round(&w).await;
        assert_eq!(done.prepared.len(), 1, "{role:?}");
        assert_eq!(!done.sent.is_empty(), sends, "{role:?}");
        held.push((invoice.id, sends));
    }
    for (document, sends) in held {
        let status = if sends { "sent" } else { "pending" };
        assert_eq!(w.rows(document).await, [(1, status.into())]);
    }
    let sql = "SELECT count(*) FROM mail_messages";
    assert_eq!(w.count(sql).await, 1);
    w.drop().await;
}
