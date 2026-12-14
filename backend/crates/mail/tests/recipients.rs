#![cfg(test)]

pub mod support;

use clients::{AddContact, ContactInput};
use documents::Document;
use invoicing::CreditInvoice;
use mail::mail_draft;
use support::World;

async fn to(w: &World, document: &Document) -> Vec<String> {
    mail_draft(w.db(), w.org, document.id).await.unwrap().to
}

async fn contact(w: &World, email: &str, edit: fn(&mut ContactInput)) {
    let mut input = ContactInput {
        name: "Fictional Contact".into(),
        email: Some(email.into()),
        ..ContactInput::default()
    };
    edit(&mut input);
    let client_id = w.client;
    w.run(AddContact { client_id, input }).await.unwrap();
}

#[tokio::test]
async fn r5_drafts_pick_the_recipients_by_document_kind() {
    let w = World::new().await;
    let invoice = w.invoice(None).await;
    let quote = w.quote().await;
    let credit = CreditInvoice {
        id: invoice.id,
        expected_version: invoice.version,
    };
    let credit = w.run(credit).await.unwrap();
    let credit = w.issue(&credit).await;
    let buyer = ["buyer@example.com"];
    assert_eq!(to(&w, &invoice).await, buyer);
    assert_eq!(to(&w, &quote).await, buyer);
    contact(&w, "primary@example.com", |_| {}).await;
    assert_eq!(to(&w, &invoice).await, buyer);
    assert_eq!(to(&w, &credit).await, buyer);
    assert_eq!(to(&w, &quote).await, ["primary@example.com"]);
    contact(&w, "ap@example.com", |i| i.receives_invoices = true).await;
    contact(&w, "sales@example.com", |i| i.receives_quotes = true).await;
    contact(&w, "AP@example.com", |i| i.receives_invoices = true).await;
    assert_eq!(to(&w, &invoice).await, ["ap@example.com"]);
    assert_eq!(to(&w, &credit).await, ["ap@example.com"]);
    assert_eq!(to(&w, &quote).await, ["sales@example.com"]);
    w.drop().await;
}

#[tokio::test]
async fn e3_a_client_without_contacts_or_email_gets_an_empty_to() {
    let w = World::new().await;
    let invoice = w.invoice(None).await;
    let quote = w.quote().await;
    let sql = "UPDATE clients SET email = NULL WHERE id = $1";
    let query = sqlx::query(sql).bind(w.client);
    query.execute(w.db().pool()).await.unwrap();
    assert_eq!(to(&w, &invoice).await, Vec::<String>::new());
    assert_eq!(to(&w, &quote).await, Vec::<String>::new());
    w.drop().await;
}
