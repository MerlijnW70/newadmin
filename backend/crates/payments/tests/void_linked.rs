#![cfg(test)]

use commands::Batch;
use kernel::{Actor, ActorKind, AppError, MembershipRole as R};
use payment_world::{World, record};
use payments::{PAYMENT_LINKED, VoidPayment, document_payments};
use sqlx::types::Uuid;

#[path = "support/payment_world.rs"]
pub mod payment_world;

fn void(id: Uuid) -> VoidPayment {
    VoidPayment {
        id,
        reason: "Fictional mistake".into(),
    }
}

fn linked_refusal() -> AppError {
    AppError::Conflict {
        code: PAYMENT_LINKED,
        message: "The payment comes from a bank transaction; unmatch the bank transaction instead"
            .into(),
    }
}

impl World {
    async fn voided(&self, invoice: Uuid) -> Vec<bool> {
        let found = document_payments(self.db(), self.org, invoice)
            .await
            .unwrap();
        found.payments.iter().map(|p| p.voided).collect()
    }

    async fn transaction_status(&self, id: Uuid) -> String {
        let sql = "SELECT status FROM bank_transactions WHERE id = $1";
        let query = sqlx::query_scalar(sql).bind(id);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn last_audit(&self) -> (String, String) {
        let sql = "SELECT command, outcome FROM audit_log ORDER BY id DESC LIMIT 1";
        let query = sqlx::query_as(sql);
        query.fetch_one(self.db().pool()).await.unwrap()
    }
}

#[tokio::test]
async fn e1_a_matched_payment_cannot_be_voided_on_its_own() {
    let mut w = World::new().await;
    let invoice = w.invoice().await;
    let payment = w.run(record(invoice, "121.00")).await.unwrap();
    let transaction = w.linked(payment.id, "121.00").await;
    assert_eq!(w.run(void(payment.id)).await, Err(linked_refusal()));
    assert_eq!(w.voided(invoice).await, [false]);
    assert_eq!(w.transaction_status(transaction).await, "matched");
    let audit = ("payments.void".to_string(), "error".to_string());
    assert_eq!(w.last_audit().await, audit);
    w.drop().await;
}

#[tokio::test]
async fn e1_a_manual_payment_is_voided_as_before() {
    let mut w = World::new().await;
    let invoice = w.invoice().await;
    let manual = w.run(record(invoice, "21.00")).await.unwrap();
    let matched = w.run(record(invoice, "100.00")).await.unwrap();
    w.linked(matched.id, "100.00").await;
    let voided = w.run(void(manual.id)).await.unwrap();
    assert!(voided.voided);
    assert_eq!(voided.void_reason.as_deref(), Some("Fictional mistake"));
    assert_eq!(w.voided(invoice).await, [true, false]);
    w.drop().await;
}

#[tokio::test]
async fn e1_after_reopening_the_transaction_its_payment_is_voided() {
    let mut w = World::new().await;
    let invoice = w.invoice().await;
    let payment = w.run(record(invoice, "121.00")).await.unwrap();
    let transaction = w.linked(payment.id, "121.00").await;
    let actor = Actor {
        user_id: w.user,
        kind: ActorKind::Human,
    };
    let mut batch = Batch::begin(w.db(), actor, w.org, R::Owner).await.unwrap();
    let sql = "UPDATE bank_transactions SET status = 'unmatched', decided_by = NULL, \
               decided_at = NULL WHERE id = $1";
    let query = sqlx::query(sql).bind(transaction);
    query.execute(batch.conn()).await.unwrap();
    let voided = batch.run(void(payment.id)).await.unwrap();
    batch.commit().await.unwrap();
    assert!(voided.voided);
    assert_eq!(w.voided(invoice).await, [true]);
    assert_eq!(w.transaction_status(transaction).await, "unmatched");
    w.drop().await;
}
