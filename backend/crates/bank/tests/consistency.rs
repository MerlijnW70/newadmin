#![cfg(test)]

pub mod support;

use std::time::Duration;

use bank::model::OUTSTANDING_CHANGED;
use bank::{
    Allocation, AutoMatchResult, MatchTransaction, SkippedTransaction, UnmatchTransaction,
    auto_match, match_transaction, unmatch_transaction,
};
use kernel::MembershipRole;
use payments::{document_payments, lock_invoices};
use sqlx::PgPool;
use sqlx::types::Uuid;
use support::{Version, World, credit, document, paying, statement, with_tx};

const OWNER: MembershipRole = MembershipRole::Owner;
const BALANCE: &str = "BM001";

fn input(transaction_id: Uuid, document_id: Uuid, amount: &str) -> MatchTransaction {
    MatchTransaction {
        transaction_id,
        allocations: vec![Allocation {
            document_id,
            amount: amount.into(),
        }],
    }
}

async fn waiting(pool: &PgPool) -> i64 {
    let sql = "SELECT count(*) FROM pg_locks l JOIN pg_stat_activity a ON a.pid = l.pid \
               WHERE NOT l.granted AND a.datname = current_database()";
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

async fn until_waiting(pool: &PgPool, count: i64) {
    for _ in 0..500 {
        if waiting(pool).await == count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(waiting(pool).await, count);
}

impl World {
    async fn transactions(&self) -> Vec<Uuid> {
        let sql = "SELECT t.id FROM bank_transactions t JOIN bank_statements s \
                   ON s.id = t.statement_id ORDER BY s.statement_ref, t.position";
        sqlx::query_scalar(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap()
    }

    async fn status(&self, document: Uuid) -> (String, String) {
        let found = document_payments(self.db(), self.org, document)
            .await
            .unwrap();
        (found.summary.outstanding, found.summary.status)
    }

    async fn transaction_status(&self, id: Uuid) -> String {
        let sql = "SELECT status FROM bank_transactions WHERE id = $1";
        let query = sqlx::query_scalar(sql).bind(id);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn refused_commit(&self, sql: &str, id: Uuid) -> (String, String) {
        let mut tx = self.db().pool().begin().await.unwrap();
        let query = sqlx::query(sql).bind(id).bind(self.user.as_uuid());
        query.execute(&mut *tx).await.unwrap();
        let error = tx.commit().await.unwrap_err();
        let error = error.as_database_error().unwrap();
        let code = error.code().map(String::from).unwrap_or_default();
        (code, error.message().to_string())
    }
}

fn pair(a: &str, b: &str) -> (String, String) {
    (a.to_string(), b.to_string())
}

#[tokio::test]
async fn e2_the_database_keeps_matched_transactions_balanced() {
    let w = World::new().await;
    let invoice = w.invoice(0, "F-2026-0001", "100.00").await;
    let entries = vec![credit("121.00"), credit("5.00")];
    let xml = document(Version::V02, &[statement("S-1", entries)]);
    w.import(&xml).await.unwrap();
    let ids = w.transactions().await;
    let matched = match_transaction(
        w.db(),
        w.actor(),
        w.org,
        OWNER,
        input(ids[0], invoice, "121.00"),
    )
    .await
    .unwrap();
    let payment = matched.payment_ids[0];
    let void = "UPDATE payments SET voided_at = now(), voided_by = $2, \
                void_reason = 'Direct' WHERE id = $1";
    let (code, message) = w.refused_commit(void, payment).await;
    assert_eq!(code, BALANCE);
    assert!(message.contains(&ids[0].to_string()), "{message}");
    let bare = "UPDATE bank_transactions SET status = 'matched', decided_by = $2, \
                decided_at = now() WHERE id = $1";
    let (code, message) = w.refused_commit(bare, ids[1]).await;
    assert_eq!(code, BALANCE);
    assert!(message.contains(&ids[1].to_string()), "{message}");
    let extra = w.pay(invoice, "5.00").await;
    let link = "INSERT INTO bank_matches (transaction_id, payment_id, organization_id) \
                SELECT $2, id, organization_id FROM payments WHERE id = $1";
    let mut tx = w.db().pool().begin().await.unwrap();
    let query = sqlx::query(link).bind(extra.id).bind(ids[0]);
    query.execute(&mut *tx).await.unwrap();
    let error = tx.commit().await.unwrap_err();
    let code = error.as_database_error().and_then(|e| e.code());
    assert_eq!(code.as_deref(), Some(BALANCE));
    assert_eq!(w.transaction_status(ids[0]).await, "matched");
    assert_eq!(w.transaction_status(ids[1]).await, "unmatched");
    let unmatch = UnmatchTransaction {
        transaction_id: ids[0],
        reason: "Wrong invoice".into(),
    };
    let reopened = unmatch_transaction(w.db(), w.actor(), w.org, OWNER, unmatch)
        .await
        .unwrap();
    assert_eq!(reopened.status, "unmatched");
    assert_eq!(w.status(invoice).await, pair("116.00", "partial"));
    w.drop().await;
}

#[tokio::test]
async fn e3_parallel_auto_matches_pay_an_invoice_once() {
    let w = World::new().await;
    let invoice = w.invoice(0, "F-2026-0001", "100.00").await;
    for id in ["S-1", "S-2"] {
        let paid = with_tx(credit("121.00"), paying("Invoice F-2026-0001"));
        let xml = document(Version::V02, &[statement(id, vec![paid])]);
        w.import(&xml).await.unwrap();
    }
    let ids = w.transactions().await;
    let sql = "SELECT id FROM bank_statements ORDER BY statement_ref";
    let statements: Vec<Uuid> = sqlx::query_scalar(sql)
        .fetch_all(w.db().pool())
        .await
        .unwrap();
    let mut holder = w.db().tenant_tx(w.org).await.unwrap();
    let locked = lock_invoices(holder.conn(), &[invoice]).await.unwrap();
    assert_eq!(locked, [invoice]);
    let run = |statement_id: Uuid| {
        let db = w.db().clone();
        let (actor, org) = (w.actor(), w.org);
        tokio::spawn(async move { auto_match(&db, actor, org, OWNER, statement_id).await })
    };
    let first = run(statements[0]);
    let second = run(statements[1]);
    until_waiting(w.db().pool(), 2).await;
    holder.commit().await.unwrap();
    let results = [
        first.await.unwrap().unwrap(),
        second.await.unwrap().unwrap(),
    ];
    let winner = usize::from(results[0].matched.is_empty());
    let loser = 1 - winner;
    let won = AutoMatchResult {
        matched: vec![ids[winner]],
        skipped: Vec::new(),
    };
    let skipped = SkippedTransaction {
        transaction_id: ids[loser],
        code: OUTSTANDING_CHANGED.as_str().into(),
    };
    let lost = AutoMatchResult {
        matched: Vec::new(),
        skipped: vec![skipped],
    };
    assert_eq!(results[winner], won);
    assert_eq!(results[loser], lost);
    assert_eq!(w.transaction_status(ids[loser]).await, "unmatched");
    assert_eq!(w.status(invoice).await, pair("0.00", "settled"));
    assert_eq!(w.count("payments").await, 1);
    assert_eq!(w.count("bank_matches").await, 1);
    w.drop().await;
}

#[tokio::test]
async fn e4_a_manual_match_may_overpay_after_waiting_for_the_lock() {
    let w = World::new().await;
    let invoice = w.invoice(0, "F-2026-0001", "100.00").await;
    let xml = document(Version::V02, &[statement("S-1", vec![credit("200.00")])]);
    w.import(&xml).await.unwrap();
    let id = w.transactions().await[0];
    let mut holder = w.db().tenant_tx(w.org).await.unwrap();
    lock_invoices(holder.conn(), &[invoice]).await.unwrap();
    let db = w.db().clone();
    let (actor, org) = (w.actor(), w.org);
    let manual = input(id, invoice, "200.00");
    let task = tokio::spawn(async move { match_transaction(&db, actor, org, OWNER, manual).await });
    until_waiting(w.db().pool(), 1).await;
    assert_eq!(w.count("payments").await, 0);
    holder.commit().await.unwrap();
    let matched = task.await.unwrap().unwrap();
    assert_eq!(matched.status, "matched");
    assert_eq!(w.status(invoice).await, pair("-79.00", "overpaid"));
    w.drop().await;
}
