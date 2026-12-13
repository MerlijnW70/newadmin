#![cfg(test)]

pub mod support;

use commands::{AuditTrail, Batch, PERMISSION_DENIED, execute};
use kernel::{ActorKind, AppError, AppResult, MembershipRole as R};
use payments::{RecordPayment, lock_invoices};
use reminders::query::{INVALID_STATUS, ReminderQuery};
use reminders::send::{NO_RECIPIENT, NOT_PENDING, OBSOLETE};
use reminders::{
    DismissReminder, ReminderView, SendReminder, SentReminder, document_reminders, list_reminders,
    prepare_due, send_reminder,
};
use serde_json::{Value, json};
use support::World;
use uuid::Uuid;

async fn prepared(w: &World) -> Vec<Uuid> {
    prepare_due(w.db(), w.org).await.unwrap().prepared
}

async fn send_as(w: &World, role: R, id: Uuid) -> AppResult<SentReminder> {
    let actor = (w.actor(ActorKind::Human), w.org, role);
    let input = SendReminder { reminder_id: id };
    send_reminder(w.db(), actor, AuditTrail::default(), input, false).await
}

async fn send(w: &World, id: Uuid) -> AppResult<SentReminder> {
    send_as(w, R::Owner, id).await
}

async fn audit(w: &World, command: &str) -> Vec<(String, Option<String>, Value)> {
    let sql = "SELECT outcome, error_code, input FROM audit_log WHERE command = $1 ORDER BY id";
    let query = sqlx::query_as(sql).bind(command);
    query.fetch_all(w.db().pool()).await.unwrap()
}

async fn list(w: &World, status: Option<&str>) -> Vec<ReminderView> {
    let query = ReminderQuery {
        status: status.map(String::from),
    };
    list_reminders(w.db(), w.org, query).await.unwrap()
}

fn conflict(error: &AppError) -> (&'static str, u16) {
    (error.code().as_str(), error.status_code())
}

#[tokio::test]
async fn r5_send_queues_the_mail_with_the_pdf_and_marks_the_reminder_sent() {
    let w = World::new().await;
    let invoice = w.overdue(w.company, 9).await;
    let id = prepared(&w).await[0];
    let sent = send(&w, id).await.unwrap();
    let reminder = &sent.reminder;
    assert_eq!(reminder.status, "sent");
    assert_eq!(reminder.decided_by, Some(w.user.as_uuid()));
    assert!(reminder.decided_at.is_some());
    assert_eq!(reminder.mail_id, Some(sent.mail.id));
    assert_eq!(reminder.number, invoice.number.clone().unwrap());
    assert_eq!(reminder.client_name, "Fictional Buyer BV");
    let mail = &sent.mail;
    assert_eq!(mail.document_id, invoice.id);
    assert_eq!(mail.to, ["buyer@example.com"]);
    assert_eq!(mail.cc, Vec::<String>::new());
    assert!(!mail.ai_drafted);
    let number = invoice.number.clone().unwrap();
    assert_eq!(
        mail.subject,
        format!("Herinnering: factuur {number} van Fictional Seller BV")
    );
    let files: Vec<&str> = mail
        .attachments
        .iter()
        .map(|a| a.content_type.as_str())
        .collect();
    assert_eq!(files, ["application/pdf"]);
    let sql = "SELECT body FROM mail_messages WHERE id = $1";
    let body: String = sqlx::query_scalar(sql)
        .bind(mail.id)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert!(body.starts_with("Beste klant,\n\nFactuur "), "{body}");
    assert!(
        body.contains("€ 96,80. Aantal dagen na de vervaldatum: 9."),
        "{body}"
    );
    assert!(body.contains("BE68 5390 0754 7034"), "{body}");
    assert!(
        body.contains(&format!("betalingskenmerk {number}.")),
        "{body}"
    );
    let sql = "SELECT count(*) FROM outbox_events WHERE topic = 'mail.queued'";
    assert_eq!(w.count(sql).await, 1);
    let recorded = audit(&w, "reminders.send").await;
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].0, "ok");
    assert_eq!(
        recorded[0].2["input"],
        json!({ "reminder_id": id, "auto_send": false })
    );
    assert_eq!(recorded[0].2["output"]["status"], "pending");
    assert_eq!(audit(&w, "mail.send_document").await.len(), 1);
    let sql = "SELECT count(*) FROM audit_log WHERE command = 'reminders.send' \
               AND subject_type = 'document' AND subject_id = $1";
    let subject: i64 = sqlx::query_scalar(sql)
        .bind(invoice.id)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(subject, 1);
    let again = send(&w, id).await.unwrap_err();
    assert_eq!(conflict(&again), (NOT_PENDING.as_str(), 409));
    w.drop().await;
}

#[tokio::test]
async fn e1_send_uses_the_amount_outstanding_at_send_time() {
    let w = World::new().await;
    let invoice = w.overdue(w.company, 9).await;
    let id = prepared(&w).await[0];
    w.pay(&invoice, "50.00").await;
    let sent = send(&w, id).await.unwrap();
    assert_eq!(sent.reminder.outstanding, "96.80");
    let sql = "SELECT body FROM mail_messages WHERE id = $1";
    let body: String = sqlx::query_scalar(sql)
        .bind(sent.mail.id)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert!(
        body.contains("Het openstaande bedrag is € 46,80."),
        "{body}"
    );
    w.drop().await;
}

#[tokio::test]
async fn r5_a_paid_invoice_makes_the_reminder_obsolete() {
    let w = World::new().await;
    let invoice = w.overdue(w.company, 9).await;
    let id = prepared(&w).await[0];
    w.pay(&invoice, "96.80").await;
    let error = send(&w, id).await.unwrap_err();
    assert_eq!(conflict(&error), (OBSOLETE.as_str(), 409));
    let rows = list(&w, None).await;
    assert_eq!(rows[0].status, "cancelled");
    assert_eq!(rows[0].decided_by, None);
    assert!(rows[0].decided_at.is_some());
    assert_eq!(w.count("SELECT count(*) FROM mail_messages").await, 0);
    let recorded = audit(&w, "reminders.send").await;
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].2["output"]["status"], "cancelled");
    w.drop().await;
}

#[tokio::test]
async fn r5_a_client_without_email_has_no_recipient() {
    let w = World::new().await;
    w.overdue(w.silent, 9).await;
    let id = prepared(&w).await[0];
    let error = send(&w, id).await.unwrap_err();
    assert_eq!(conflict(&error), (NO_RECIPIENT.as_str(), 409));
    assert_eq!(list(&w, None).await[0].status, "pending");
    let recorded = audit(&w, "reminders.send").await;
    let input = json!({ "reminder_id": id, "auto_send": false });
    assert_eq!(
        recorded,
        [("error".into(), Some(NO_RECIPIENT.to_string()), input)]
    );
    w.drop().await;
}

#[tokio::test]
async fn r5_read_only_and_unknown_reminders_are_refused() {
    let w = World::new().await;
    w.overdue(w.company, 9).await;
    let id = prepared(&w).await[0];
    let denied = send_as(&w, R::ReadOnly, id).await.unwrap_err();
    assert_eq!(denied.code(), PERMISSION_DENIED);
    let recorded = audit(&w, "reminders.send").await;
    assert_eq!(recorded[0].0, "denied");
    let missing = send(&w, Uuid::from_u128(1)).await.unwrap_err();
    assert_eq!(missing, AppError::NotFound);
    let dismiss = DismissReminder {
        reminder_id: Uuid::from_u128(1),
    };
    assert_eq!(w.run(dismiss).await, Err(AppError::NotFound));
    w.drop().await;
}

#[tokio::test]
async fn r5_dismiss_marks_a_pending_reminder_and_is_audited() {
    let w = World::new().await;
    let invoice = w.overdue(w.company, 9).await;
    let id = prepared(&w).await[0];
    let dismissed = w.run(DismissReminder { reminder_id: id }).await.unwrap();
    assert_eq!(dismissed.status, "dismissed");
    assert_eq!(dismissed.decided_by, Some(w.user.as_uuid()));
    assert!(dismissed.decided_at.is_some());
    assert_eq!(dismissed.mail_id, None);
    let again = w
        .run(DismissReminder { reminder_id: id })
        .await
        .unwrap_err();
    assert_eq!(conflict(&again), (NOT_PENDING.as_str(), 409));
    let error = send(&w, id).await.unwrap_err();
    assert_eq!(error.code(), NOT_PENDING);
    let recorded = audit(&w, "reminders.dismiss").await;
    assert_eq!(recorded[0].0, "ok");
    assert_eq!(recorded[0].2["input"], json!({ "reminder_id": id }));
    assert_eq!(recorded[0].2["output"]["status"], "dismissed");
    let sql = "SELECT subject_id FROM audit_log WHERE command = 'reminders.dismiss'";
    let subject: Uuid = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(subject, invoice.id);
    w.drop().await;
}

#[tokio::test]
async fn r6_lists_are_newest_first_and_filtered_by_status() {
    let w = World::new().await;
    let first = w.overdue(w.company, 30).await;
    let second = w.overdue(w.person, 20).await;
    let ids = prepared(&w).await;
    w.run(DismissReminder {
        reminder_id: ids[0],
    })
    .await
    .unwrap();
    let all = list(&w, None).await;
    let documents: Vec<Uuid> = all.iter().map(|row| row.document_id).collect();
    assert_eq!(documents, [second.id, first.id]);
    assert_eq!(all[0].client_name, "Fictional Person");
    assert_eq!(all[0].level, 1);
    assert_eq!(all[0].days_overdue, 20);
    assert_eq!(all[0].outstanding, "96.80");
    let pending = list(&w, Some("pending")).await;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].document_id, second.id);
    assert_eq!(list(&w, Some("dismissed")).await[0].id, ids[0]);
    assert_eq!(list(&w, Some("sent")).await, []);
    let query = ReminderQuery {
        status: Some("open".into()),
    };
    let error = list_reminders(w.db(), w.org, query).await.unwrap_err();
    assert_eq!(
        (error.code().as_str(), error.status_code()),
        (INVALID_STATUS.as_str(), 400)
    );
    let own = document_reminders(w.db(), w.org, first.id).await.unwrap();
    assert_eq!(own.len(), 1);
    assert_eq!(own[0].id, ids[0]);
    let missing = document_reminders(w.db(), w.org, Uuid::from_u128(3)).await;
    assert_eq!(missing, Err(AppError::NotFound));
    let foreign = document_reminders(w.db(), w.other, first.id).await;
    assert_eq!(foreign, Err(AppError::NotFound));
    w.drop().await;
}

async fn waiting(w: &World) -> i64 {
    let sql = "SELECT count(*) FROM pg_locks l JOIN pg_stat_activity a ON a.pid = l.pid \
               WHERE NOT l.granted AND a.datname = current_database()";
    sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap()
}

async fn until_waiting(w: &World, count: i64) {
    for _ in 0..500 {
        if waiting(w).await == count {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(waiting(w).await, count);
}

fn full_payment(document_id: Uuid, paid_on: String) -> RecordPayment {
    RecordPayment {
        document_id,
        amount: "96.80".into(),
        paid_on,
        method: "bank_transfer".into(),
        reference: None,
        note: None,
    }
}

#[tokio::test]
async fn e5_a_payment_waits_while_the_invoice_is_locked() {
    let w = World::new().await;
    let invoice = w.overdue(w.company, 9).await;
    let id = prepared(&w).await[0];
    let mut holder = w.db().tenant_tx(w.org).await.unwrap();
    lock_invoices(holder.conn(), &[invoice.id]).await.unwrap();
    let payment = full_payment(invoice.id, w.date(0).await);
    let (db, actor, org) = (w.db().clone(), w.actor(ActorKind::Human), w.org);
    let task = tokio::spawn(async move { execute(&db, actor, org, R::Owner, payment).await });
    until_waiting(&w, 1).await;
    assert_eq!(w.count("SELECT count(*) FROM payments").await, 0);
    holder.commit().await.unwrap();
    task.await.unwrap().unwrap();
    let error = send(&w, id).await.unwrap_err();
    assert_eq!(conflict(&error), (OBSOLETE.as_str(), 409));
    w.drop().await;
}

#[tokio::test]
async fn e5_a_send_waits_for_a_pending_payment_and_then_cancels() {
    let w = World::new().await;
    let invoice = w.overdue(w.company, 9).await;
    let id = prepared(&w).await[0];
    let actor = w.actor(ActorKind::Human);
    let mut payer = Batch::begin(w.db(), actor, w.org, R::Owner).await.unwrap();
    let payment = full_payment(invoice.id, w.date(0).await);
    payer.run(payment).await.unwrap();
    let (db, org) = (w.db().clone(), w.org);
    let input = SendReminder { reminder_id: id };
    let trail = AuditTrail::default();
    let task = tokio::spawn(async move {
        send_reminder(&db, (actor, org, R::Owner), trail, input, false).await
    });
    until_waiting(&w, 1).await;
    payer.commit().await.unwrap();
    let error = task.await.unwrap().unwrap_err();
    assert_eq!(conflict(&error), (OBSOLETE.as_str(), 409));
    let rows = list(&w, None).await;
    assert_eq!(rows[0].status, "cancelled");
    assert_eq!(w.count("SELECT count(*) FROM mail_messages").await, 0);
    w.drop().await;
}
