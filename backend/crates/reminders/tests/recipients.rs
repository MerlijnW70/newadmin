#![cfg(test)]

pub mod support;

use clients::{AddContact, ContactInput};
use commands::AuditTrail;
use kernel::{ActorKind, AppResult, MembershipRole as R};
use reminders::send::NO_RECIPIENT;
use reminders::{SendReminder, SentReminder, prepare_due, send_reminder};
use support::World;
use uuid::Uuid;

async fn send_first(w: &World) -> AppResult<SentReminder> {
    let id = prepare_due(w.db(), w.org).await.unwrap().prepared[0];
    let actor = (w.actor(ActorKind::Human), w.org, R::Owner);
    let input = SendReminder { reminder_id: id };
    send_reminder(w.db(), actor, AuditTrail::default(), input, false).await
}

async fn contact(w: &World, client_id: Uuid, email: &str, edit: fn(&mut ContactInput)) {
    let mut input = ContactInput {
        name: "Fictional Contact".into(),
        email: Some(email.into()),
        ..ContactInput::default()
    };
    edit(&mut input);
    w.run(AddContact { client_id, input }).await.unwrap();
}

#[tokio::test]
async fn r5_reminders_go_to_the_reminder_contacts_once() {
    let w = World::new().await;
    w.overdue(w.company, 9).await;
    contact(&w, w.company, "primary@example.com", |_| {}).await;
    contact(&w, w.company, "dun@example.com", |i| {
        i.receives_reminders = true
    })
    .await;
    let both = |i: &mut ContactInput| {
        i.receives_reminders = true;
        i.receives_invoices = true;
    };
    contact(&w, w.company, "Dun@Example.com", both).await;
    contact(&w, w.company, "ap@example.com", both).await;
    let sent = send_first(&w).await.unwrap();
    assert_eq!(sent.mail.to, ["dun@example.com", "ap@example.com"]);
    w.drop().await;
}

#[tokio::test]
async fn r5_without_reminder_contacts_the_invoice_recipients_get_it() {
    let w = World::new().await;
    w.overdue(w.silent, 9).await;
    contact(&w, w.silent, "primary@example.com", |_| {}).await;
    contact(&w, w.silent, "ap@example.com", |i| {
        i.receives_invoices = true
    })
    .await;
    let sent = send_first(&w).await.unwrap();
    assert_eq!(sent.mail.to, ["ap@example.com"]);
    w.drop().await;
}

#[tokio::test]
async fn e3_contacts_without_a_role_do_not_make_a_recipient() {
    let w = World::new().await;
    w.overdue(w.silent, 9).await;
    contact(&w, w.silent, "primary@example.com", |_| {}).await;
    let refused = send_first(&w).await.unwrap_err();
    assert_eq!(refused.code(), NO_RECIPIENT);
    assert_eq!(refused.status_code(), 409);
    w.drop().await;
}
