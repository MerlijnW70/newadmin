#![cfg(test)]

pub mod support;

use bank::{
    BankTransaction, MatchRule, OpenItem, TransactionsQuery, auto_match, list_transactions,
    open_items,
};
use kernel::MembershipRole;
use payments::{ReceivablesQuery, document_payments, receivables};
use sqlx::types::Uuid;
use support::{Version, World, debit, document, paying, statement, with_tx};

impl World {
    async fn refund(&self, remittance: &str) -> Uuid {
        let entry = with_tx(debit("121.00"), paying(remittance));
        let xml = document(Version::V02, &[statement("S-1", vec![entry])]);
        self.import(&xml).await.unwrap().statements[0].id
    }

    async fn transactions(&self) -> Vec<BankTransaction> {
        let found = list_transactions(self.db(), self.org, TransactionsQuery::default()).await;
        found.unwrap().items
    }

    async fn auto(&self, statement_id: Uuid) -> Vec<Uuid> {
        let owner = MembershipRole::Owner;
        let result = auto_match(self.db(), self.actor(), self.org, owner, statement_id).await;
        result.unwrap().matched
    }

    async fn open(&self) -> Vec<OpenItem> {
        let mut tx = self.db().tenant_tx(self.org).await.unwrap();
        let items = open_items(tx.conn()).await.unwrap();
        tx.commit().await.unwrap();
        items
    }

    async fn overpaid(&self) -> Vec<Uuid> {
        let query = ReceivablesQuery {
            status: Some("overpaid".into()),
            ..ReceivablesQuery::default()
        };
        let page = receivables(self.db(), self.org, query).await.unwrap();
        page.items.iter().map(|item| item.document_id).collect()
    }

    async fn draft_credit(&self, invoice: Uuid) {
        let sql = "INSERT INTO documents (organization_id, kind, client_id, locale, \
                   related_document_id, relation) \
                   SELECT organization_id, 'credit_note', client_id, 'nl', id, 'credits' \
                   FROM documents WHERE id = $1";
        let query = sqlx::query(sql).bind(invoice);
        query.execute(self.db().pool()).await.unwrap();
    }
}

fn numbers(list: &[&str]) -> Vec<String> {
    list.iter().map(|number| number.to_string()).collect()
}

#[tokio::test]
async fn e4_a_refund_debit_settles_the_overpaid_invoice() {
    let w = World::new().await;
    let invoice = w.invoice(0, "F-2026-0001", "100.00").await;
    w.pay(invoice, "121.00").await;
    w.credit(invoice, "C-2026-0001", "-100.00").await;
    assert_eq!(w.overpaid().await, [invoice]);
    let statement_id = w.refund("Refund credit note C-2026-0001").await;
    let listed = w.transactions().await;
    let found = &listed[0].suggestions;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].rule, MatchRule::Exact);
    assert_eq!(found[0].document_id, invoice);
    assert_eq!(found[0].number, "F-2026-0001");
    assert_eq!(found[0].outstanding, "-121.00");
    assert_eq!(found[0].credit_note_number.as_deref(), Some("C-2026-0001"));
    assert!(listed[0].auto_matchable);
    assert_eq!(w.auto(statement_id).await, [listed[0].id]);
    let after = w.transactions().await;
    assert_eq!(after[0].status, "matched");
    let paid = document_payments(w.db(), w.org, invoice).await.unwrap();
    assert_eq!(paid.payments.len(), 2);
    assert_eq!(paid.payments[1].amount, "-121.00");
    assert_eq!(paid.payments[1].method, "bank_transfer");
    assert_eq!(paid.payments[1].id, after[0].payment_ids[0]);
    assert_eq!(paid.summary.outstanding, "0.00");
    assert_eq!(paid.summary.status, "settled");
    assert_eq!(w.overpaid().await, Vec::<Uuid>::new());
    w.drop().await;
}

#[tokio::test]
async fn e5_a_credited_unpaid_invoice_is_no_open_item() {
    let w = World::new().await;
    let invoice = w.invoice(0, "F-2026-0001", "100.00").await;
    w.credit(invoice, "C-2026-0001", "-100.00").await;
    let other = w.invoice(1, "F-2026-0002", "50.00").await;
    let open = w.open().await;
    let ids: Vec<Uuid> = open.iter().map(|item| item.document_id).collect();
    assert_eq!(ids, [other]);
    let statement_id = w.refund("Refund credit note C-2026-0001").await;
    let listed = w.transactions().await;
    assert_eq!(listed[0].suggestions, []);
    assert!(!listed[0].auto_matchable);
    assert_eq!(w.auto(statement_id).await, Vec::<Uuid>::new());
    let after = w.transactions().await;
    assert_eq!(after[0].status, "unmatched");
    assert_eq!(after[0].payment_ids, Vec::<Uuid>::new());
    w.drop().await;
}

#[tokio::test]
async fn e6_open_items_carry_their_own_sorted_credit_numbers() {
    let w = World::new().await;
    let first = w.invoice(0, "F-2026-0001", "100.00").await;
    let second = w.invoice(1, "F-2026-0002", "100.00").await;
    let third = w.invoice(0, "F-2026-0003", "100.00").await;
    let plain = w.invoice(1, "F-2026-0004", "100.00").await;
    w.credit(first, "C-2026-0005", "-10.00").await;
    w.credit(second, "C-2026-0004", "-10.00").await;
    w.credit(first, "C-2026-0003", "-10.00").await;
    w.credit(third, "C-2026-0002", "-10.00").await;
    w.credit(third, "C-2026-0001", "-10.00").await;
    w.draft_credit(second).await;
    let open = w.open().await;
    let found: Vec<(Uuid, Vec<String>)> = open
        .into_iter()
        .map(|item| (item.document_id, item.credit_numbers))
        .collect();
    let expected = [
        (first, numbers(&["C-2026-0003", "C-2026-0005"])),
        (second, numbers(&["C-2026-0004"])),
        (third, numbers(&["C-2026-0001", "C-2026-0002"])),
        (plain, Vec::new()),
    ];
    assert_eq!(found, expected);
    w.drop().await;
}
