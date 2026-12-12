#![cfg(test)]

pub mod support;

use std::time::Duration;

use bank::link::PAYMENT_ALREADY_LINKED;
use bank::model::ALLOCATION_MISMATCH;
use bank::model::TRANSACTION_NOT_OPEN;
use bank::{BankTransaction, IgnoreTransaction, LinkBankTransaction};
use commands::execute;
use kernel::Code;
use kernel::{AppError, AppResult, FieldError, MembershipRole};
use payments::commands::PAYMENT_VOIDED;
use payments::{RecordPayment, VoidPayment};
use sqlx::types::Uuid;
use support::{Version, World, credit, document, statement};

fn mismatch() -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: "payment_ids".into(),
            code: ALLOCATION_MISMATCH,
            detail: None,
            message: "Give 1 to 20 distinct payments with the sign of the transaction that add \
                      up to its amount"
                .into(),
        }],
    }
}

fn conflict(code: Code, message: &str) -> AppError {
    AppError::Conflict {
        code,
        message: message.into(),
    }
}

fn voided() -> AppError {
    conflict(PAYMENT_VOIDED, "The payment is already voided")
}

fn linked() -> AppError {
    conflict(
        PAYMENT_ALREADY_LINKED,
        "The payment is already linked to a bank transaction",
    )
}

fn not_open() -> AppError {
    conflict(
        TRANSACTION_NOT_OPEN,
        "The bank transaction is not in a state that allows this",
    )
}

fn link(transaction_id: Uuid, payment_ids: Vec<Uuid>) -> LinkBankTransaction {
    LinkBankTransaction {
        transaction_id,
        payment_ids,
    }
}

fn record(document_id: Uuid, amount: &str) -> RecordPayment {
    RecordPayment {
        document_id,
        amount: amount.into(),
        paid_on: "2026-01-15".into(),
        method: "bank_transfer".into(),
        reference: None,
        note: None,
    }
}

struct Scene {
    w: World,
    invoice: Uuid,
    transactions: Vec<Uuid>,
}

impl Scene {
    async fn new(amounts: &[&str]) -> Scene {
        let w = World::new().await;
        let invoice = w.invoice(0, "F-2026-0001", "1000.00").await;
        let entries = amounts.iter().map(|amount| credit(amount)).collect();
        let xml = document(Version::V02, &[statement("S-1", entries)]);
        w.import(&xml).await.unwrap();
        let sql = "SELECT id FROM bank_transactions ORDER BY position";
        let transactions = sqlx::query_scalar(sql)
            .fetch_all(w.db().pool())
            .await
            .unwrap();
        Scene {
            w,
            invoice,
            transactions,
        }
    }

    async fn pay(&self, amount: &str) -> Uuid {
        self.w.run(record(self.invoice, amount)).await.unwrap().id
    }

    async fn link(&self, index: usize, ids: Vec<Uuid>) -> AppResult<BankTransaction> {
        self.w.run(link(self.transactions[index], ids)).await
    }

    async fn status(&self, index: usize) -> String {
        let sql = "SELECT status FROM bank_transactions WHERE id = $1";
        sqlx::query_scalar(sql)
            .bind(self.transactions[index])
            .fetch_one(self.w.db().pool())
            .await
            .unwrap()
    }

    async fn untouched(&self, index: usize, matches: i64) {
        assert_eq!(self.status(index).await, "unmatched");
        assert_eq!(self.w.count("bank_matches").await, matches);
    }

    async fn drop(self) {
        self.w.drop().await;
    }
}

#[tokio::test]
async fn linking_exact_payments_matches_the_transaction() {
    let s = Scene::new(&["250.00"]).await;
    let first = s.pay("100.00").await;
    let second = s.pay("150.00").await;
    let matched = s.link(0, vec![second, first]).await.unwrap();
    assert_eq!(matched.status, "matched");
    assert_eq!(matched.decided_by, Some(s.w.user));
    assert!(matched.decided_at.is_some());
    assert_eq!(matched.ignore_reason, None);
    assert_eq!(matched.payment_ids, [first, second]);
    assert_eq!(s.w.count("bank_matches").await, 2);
    let tenant: Uuid = sqlx::query_scalar("SELECT DISTINCT organization_id FROM bank_matches")
        .fetch_one(s.w.db().pool())
        .await
        .unwrap();
    assert_eq!(tenant, s.w.org.as_uuid());
    s.drop().await;
}

#[tokio::test]
async fn r1_the_number_of_payments_and_duplicates_are_refused() {
    let s = Scene::new(&["250.00"]).await;
    assert_eq!(s.link(0, Vec::new()).await, Err(mismatch()));
    let many: Vec<Uuid> = (1..=21).map(Uuid::from_u128).collect();
    assert_eq!(s.link(0, many).await, Err(mismatch()));
    let twenty: Vec<Uuid> = (1..=20).map(Uuid::from_u128).collect();
    assert_eq!(s.link(0, twenty).await, Err(AppError::NotFound));
    let half = s.pay("125.00").await;
    assert_eq!(s.link(0, vec![half, half]).await, Err(mismatch()));
    s.untouched(0, 0).await;
    s.drop().await;
}

#[tokio::test]
async fn r1_unknown_and_foreign_payments_are_not_found() {
    let s = Scene::new(&["250.00"]).await;
    let own = s.pay("150.00").await;
    let unknown = Uuid::from_u128(77);
    assert_eq!(s.link(0, vec![own, unknown]).await, Err(AppError::NotFound));
    let foreign_invoice = s.w.invoice(2, "F-2026-0009", "500.00").await;
    let foreign = execute(
        s.w.db(),
        s.w.actor(),
        s.w.other,
        MembershipRole::Owner,
        record(foreign_invoice, "100.00"),
    )
    .await
    .unwrap()
    .id;
    assert_eq!(s.link(0, vec![own, foreign]).await, Err(AppError::NotFound));
    s.untouched(0, 0).await;
    s.drop().await;
}

#[tokio::test]
async fn r1_a_voided_payment_is_refused() {
    let s = Scene::new(&["250.00"]).await;
    let payment = s.pay("250.00").await;
    let void = VoidPayment {
        id: payment,
        reason: "Typo".into(),
    };
    s.w.run(void).await.unwrap();
    assert_eq!(s.link(0, vec![payment]).await, Err(voided()));
    s.untouched(0, 0).await;
    s.drop().await;
}

#[tokio::test]
async fn e2_a_payment_linked_to_one_transaction_cannot_link_another() {
    let s = Scene::new(&["250.00", "250.00"]).await;
    let payment = s.pay("250.00").await;
    s.link(0, vec![payment]).await.unwrap();
    assert_eq!(s.link(1, vec![payment]).await, Err(linked()));
    s.untouched(1, 1).await;
    assert_eq!(s.status(0).await, "matched");
    s.drop().await;
}

#[tokio::test]
async fn r1_payments_with_the_other_sign_are_refused_even_when_the_sum_fits() {
    let s = Scene::new(&["250.00"]).await;
    let large = s.pay("300.00").await;
    let refund = s.pay("-50.00").await;
    assert_eq!(s.link(0, vec![large, refund]).await, Err(mismatch()));
    s.untouched(0, 0).await;
    s.drop().await;
}

#[tokio::test]
async fn e1_payments_must_add_up_exactly() {
    let s = Scene::new(&["250.00"]).await;
    let first = s.pay("100.00").await;
    let second = s.pay("100.00").await;
    assert_eq!(s.link(0, vec![first, second]).await, Err(mismatch()));
    s.untouched(0, 0).await;
    let over = s.pay("150.01").await;
    assert_eq!(s.link(0, vec![first, over]).await, Err(mismatch()));
    let exact = s.pay("150.00").await;
    s.untouched(0, 0).await;
    let matched = s.link(0, vec![first, exact]).await.unwrap();
    assert_eq!(matched.payment_ids, [first, exact]);
    s.drop().await;
}

#[tokio::test]
async fn r1_only_an_unmatched_transaction_can_be_linked() {
    let s = Scene::new(&["250.00"]).await;
    let payment = s.pay("250.00").await;
    let ignore = IgnoreTransaction {
        transaction_id: s.transactions[0],
        reason: "Private transfer".into(),
    };
    s.w.run(ignore).await.unwrap();
    assert_eq!(s.link(0, vec![payment]).await, Err(not_open()));
    assert_eq!(s.w.count("bank_matches").await, 0);
    s.drop().await;
}

async fn blocked_by(s: &Scene, sql: &str, row: Uuid) {
    let mut holder = s.w.db().pool().begin().await.unwrap();
    sqlx::query(sql)
        .bind(row)
        .execute(&mut *holder)
        .await
        .unwrap();
    let payment: Uuid = sqlx::query_scalar("SELECT id FROM payments")
        .fetch_one(s.w.db().pool())
        .await
        .unwrap();
    let pending = s.link(0, vec![payment]);
    tokio::pin!(pending);
    let early = tokio::time::timeout(Duration::from_millis(500), &mut pending).await;
    assert!(early.is_err(), "{sql}");
    holder.commit().await.unwrap();
    assert_eq!(pending.await.unwrap().status, "matched");
}

#[tokio::test]
async fn r1_linking_locks_the_transaction_row_first() {
    let s = Scene::new(&["250.00"]).await;
    s.pay("250.00").await;
    let sql = "SELECT id FROM bank_transactions WHERE id = $1 FOR KEY SHARE";
    blocked_by(&s, sql, s.transactions[0]).await;
    s.drop().await;
}

#[tokio::test]
async fn r1_linking_locks_its_payments() {
    let s = Scene::new(&["250.00"]).await;
    let payment = s.pay("250.00").await;
    let sql = "SELECT id FROM payments WHERE id = $1 FOR NO KEY UPDATE";
    blocked_by(&s, sql, payment).await;
    s.drop().await;
}
