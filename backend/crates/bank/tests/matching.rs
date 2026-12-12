#![cfg(test)]

pub mod support;

use bank::model::ALLOCATION_MISMATCH;
use bank::model::TRANSACTION_NOT_OPEN;
use bank::{
    Allocation, AutoMatchResult, IgnoreTransaction, LinkBankTransaction, MatchRule,
    MatchTransaction, SkippedTransaction, TransactionsQuery, UnmatchTransaction, auto_match,
    list_statements, list_transactions, match_transaction, unmatch_transaction,
};
use commands::{SubjectType, subject_trail};
use kernel::{AppError, AppResult, FieldError, MembershipRole};
use payments::document_payments;
use sqlx::types::Uuid;
use support::{Version, World, balance, credit, document, paying, statement, with_tx};

const OWNER: MembershipRole = MembershipRole::Owner;

fn mismatch() -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: "allocations".into(),
            code: ALLOCATION_MISMATCH,
            detail: None,
            message: "Give 1 to 20 allocations with the sign of the transaction that add up to \
                      its amount"
                .into(),
        }],
    }
}

fn not_open() -> AppError {
    AppError::Conflict {
        code: TRANSACTION_NOT_OPEN,
        message: "The bank transaction is not in a state that allows this".into(),
    }
}

fn allocation(document_id: Uuid, amount: &str) -> Allocation {
    Allocation {
        document_id,
        amount: amount.into(),
    }
}

fn input(transaction_id: Uuid, allocations: Vec<Allocation>) -> MatchTransaction {
    MatchTransaction {
        transaction_id,
        allocations,
    }
}

fn reason(transaction_id: Uuid, text: &str) -> UnmatchTransaction {
    UnmatchTransaction {
        transaction_id,
        reason: text.into(),
    }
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

    async fn link(&self, input: MatchTransaction) -> AppResult<bank::BankTransaction> {
        match_transaction(self.db(), self.actor(), self.org, OWNER, input).await
    }

    async fn unlink(&self, input: UnmatchTransaction) -> AppResult<bank::BankTransaction> {
        unmatch_transaction(self.db(), self.actor(), self.org, OWNER, input).await
    }

    async fn status(&self, document: Uuid) -> (String, String) {
        let found = document_payments(self.db(), self.org, document)
            .await
            .unwrap();
        (found.summary.outstanding, found.summary.status)
    }

    async fn commands(&self) -> Vec<(String, String)> {
        let sql = "SELECT command, outcome FROM audit_log ORDER BY id";
        sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap()
    }
}

fn pair(a: &str, b: &str) -> (String, String) {
    (a.to_string(), b.to_string())
}

#[tokio::test]
async fn matching_records_a_payment_and_links_it() {
    let w = World::new().await;
    let invoice = w.invoice(0, "F-2026-0001", "100.00").await;
    let paid = with_tx(credit("121.00"), paying("Invoice F-2026-0001"));
    w.import(&document(Version::V02, &[statement("S-1", vec![paid])]))
        .await
        .unwrap();
    let id = w.transactions().await[0];
    let matched = w
        .link(input(id, vec![allocation(invoice, " 121.00 ")]))
        .await
        .unwrap();
    assert_eq!(matched.status, "matched");
    assert_eq!(matched.decided_by, Some(w.user));
    assert!(matched.decided_at.is_some());
    assert_eq!(matched.suggestions, []);
    assert!(!matched.auto_matchable);
    assert_eq!(matched.payment_ids.len(), 1);
    let payments = document_payments(w.db(), w.org, invoice).await.unwrap();
    let payment = &payments.payments[0];
    assert_eq!(payment.id, matched.payment_ids[0]);
    assert_eq!(payment.amount, "121.00");
    assert_eq!(payment.paid_on, "2026-01-15");
    assert_eq!(payment.method, "bank_transfer");
    assert_eq!(payment.reference.as_deref(), Some("BANKREF-1"));
    assert_eq!(payments.summary.status, "settled");
    assert_eq!(
        w.commands().await[1..],
        [
            pair("payments.record", "ok"),
            pair("bank.match_transaction", "ok")
        ]
    );
    assert_eq!(
        w.link(input(id, vec![allocation(invoice, "121.00")])).await,
        Err(not_open())
    );
    let unknown = input(Uuid::from_u128(5), vec![allocation(invoice, "1.00")]);
    assert_eq!(w.link(unknown).await, Err(AppError::NotFound));
    w.drop().await;
}

#[tokio::test]
async fn the_payment_reference_falls_back_to_the_end_to_end_id() {
    let w = World::new().await;
    let invoice = w.imported(0, "IMP-1", "10.00").await;
    let mut by_e2e = with_tx(credit("1.00"), paying("x"));
    by_e2e.bank_ref = None;
    let mut bare = credit("2.00");
    bare.bank_ref = None;
    let xml = document(Version::V08, &[statement("S-1", vec![by_e2e, bare])]);
    w.import(&xml).await.unwrap();
    let ids = w.transactions().await;
    w.link(input(ids[0], vec![allocation(invoice, "1")]))
        .await
        .unwrap();
    w.link(input(ids[1], vec![allocation(invoice, "2.00")]))
        .await
        .unwrap();
    let payments = document_payments(w.db(), w.org, invoice).await.unwrap();
    let references: Vec<Option<String>> = payments
        .payments
        .iter()
        .map(|p| p.reference.clone())
        .collect();
    assert_eq!(references.len(), 2);
    assert!(references.contains(&Some("E2E-0001".into())));
    assert!(references.contains(&None));
    w.drop().await;
}

#[tokio::test]
async fn allocations_must_fit_the_transaction() {
    let w = World::new().await;
    let invoice = w.imported(0, "IMP-1", "500.00").await;
    let xml = document(Version::V02, &[statement("S-1", vec![credit("30.00")])]);
    w.import(&xml).await.unwrap();
    let id = w.transactions().await[0];
    let many: Vec<Allocation> = (0..21).map(|_| allocation(invoice, "1.00")).collect();
    let twenty: Vec<Allocation> = (0..20).map(|_| allocation(invoice, "1.50")).collect();
    let cases = [
        Vec::new(),
        many,
        vec![allocation(invoice, "-1.00"), allocation(invoice, "31.00")],
        vec![allocation(invoice, "30,00")],
        vec![allocation(invoice, "29.99")],
        vec![allocation(invoice, "30.01")],
    ];
    for allocations in cases {
        assert_eq!(w.link(input(id, allocations)).await, Err(mismatch()));
    }
    assert_eq!(w.count("payments").await, 0);
    assert_eq!(w.count("bank_matches").await, 0);
    let matched = w.link(input(id, twenty)).await.unwrap();
    assert_eq!(matched.payment_ids.len(), 20);
    let member = MembershipRole::Member;
    let denied = match_transaction(w.db(), w.actor(), w.org, member, input(id, vec![])).await;
    let code = commands::batch::PERMISSION_DENIED;
    assert_eq!(denied, Err(AppError::Denied { code }));
    let last = w.commands().await.pop().unwrap();
    assert_eq!(last, pair("bank.match_transaction", "denied"));
    w.drop().await;
}

#[tokio::test]
async fn ignoring_and_reopening_an_ignored_transaction() {
    let w = World::new().await;
    let invoice = w.imported(0, "IMP-1", "5.00").await;
    let xml = document(Version::V02, &[statement("S-1", vec![credit("5.00")])]);
    w.import(&xml).await.unwrap();
    let id = w.transactions().await[0];
    let ignore = |text: &str| IgnoreTransaction {
        transaction_id: id,
        reason: text.into(),
    };
    let blank = w.run(ignore("  ")).await.unwrap_err();
    assert_eq!(blank.code(), "validation_failed");
    let ignored = w.run(ignore(" Private transfer ")).await.unwrap();
    assert_eq!(ignored.status, "ignored");
    assert_eq!(ignored.ignore_reason.as_deref(), Some("Private transfer"));
    assert_eq!(ignored.decided_by, Some(w.user));
    assert_eq!(ignored.suggestions, []);
    assert_eq!(w.run(ignore("Again")).await, Err(not_open()));
    let link = input(id, vec![allocation(invoice, "5.00")]);
    assert_eq!(w.link(link).await, Err(not_open()));
    let direct = LinkBankTransaction {
        transaction_id: id,
        payment_ids: Vec::new(),
    };
    assert_eq!(w.run(direct).await, Err(not_open()));
    let unknown = LinkBankTransaction {
        transaction_id: Uuid::from_u128(9),
        payment_ids: Vec::new(),
    };
    assert_eq!(w.run(unknown).await, Err(AppError::NotFound));
    let unknown = IgnoreTransaction {
        transaction_id: Uuid::from_u128(9),
        reason: "x".into(),
    };
    assert_eq!(w.run(unknown).await, Err(AppError::NotFound));
    let blank = w.unlink(reason(id, " ")).await.unwrap_err();
    assert_eq!(blank.code(), "validation_failed");
    let reopened = w.unlink(reason(id, "Not private")).await.unwrap();
    assert_eq!(reopened.status, "unmatched");
    assert_eq!(reopened.ignore_reason, None);
    assert_eq!(reopened.decided_by, None);
    assert_eq!(reopened.decided_at, None);
    assert!(reopened.payment_ids.is_empty());
    assert_eq!(reopened.suggestions[0].rule, MatchRule::AmountOnly);
    assert!(!reopened.auto_matchable);
    assert_eq!(w.unlink(reason(id, "Again")).await, Err(not_open()));
    let unknown = reason(Uuid::from_u128(9), "x");
    assert_eq!(w.unlink(unknown).await, Err(AppError::NotFound));
    let member = MembershipRole::Member;
    let denied = unmatch_transaction(w.db(), w.actor(), w.org, member, reason(id, "x")).await;
    assert_eq!(denied.unwrap_err().code(), "permission_denied");
    let last = w.commands().await.pop().unwrap();
    assert_eq!(last, pair("bank.reopen_transaction", "denied"));
    w.drop().await;
}

#[tokio::test]
async fn e5_a_split_payment_settles_two_invoices() {
    let w = World::new().await;
    let first = w.imported(0, "IMP-1", "100.00").await;
    let second = w.imported(1, "IMP-2", "200.00").await;
    let xml = document(Version::V02, &[statement("S-1", vec![credit("300.00")])]);
    w.import(&xml).await.unwrap();
    let id = w.transactions().await[0];
    let short = vec![allocation(first, "100.00"), allocation(second, "199.99")];
    assert_eq!(w.link(input(id, short)).await, Err(mismatch()));
    assert_eq!(w.count("payments").await, 0);
    assert_eq!(w.count("bank_matches").await, 0);
    let split = vec![allocation(first, "100.00"), allocation(second, "200.00")];
    let matched = w.link(input(id, split)).await.unwrap();
    assert_eq!(matched.payment_ids.len(), 2);
    assert_eq!(w.status(first).await, pair("0.00", "settled"));
    assert_eq!(w.status(second).await, pair("0.00", "settled"));
    assert_eq!(w.count("bank_matches").await, 2);
    w.drop().await;
}

#[tokio::test]
async fn e6_unmatching_voids_reopens_and_allows_matching_again() {
    let w = World::new().await;
    let first = w.imported(0, "IMP-1", "100.00").await;
    let second = w.imported(1, "IMP-2", "200.00").await;
    let xml = document(Version::V02, &[statement("S-1", vec![credit("300.00")])]);
    w.import(&xml).await.unwrap();
    let id = w.transactions().await[0];
    let split = || vec![allocation(first, "100.00"), allocation(second, "200.00")];
    let matched = w.link(input(id, split())).await.unwrap();
    let reopened = w.unlink(reason(id, " Wrong client ")).await.unwrap();
    assert_eq!(reopened.status, "unmatched");
    assert_eq!(reopened.payment_ids, matched.payment_ids);
    assert_eq!(w.status(first).await, pair("100.00", "open"));
    assert_eq!(w.status(second).await, pair("200.00", "open"));
    let payments = document_payments(w.db(), w.org, first).await.unwrap();
    assert!(payments.payments[0].voided);
    assert_eq!(
        payments.payments[0].void_reason.as_deref(),
        Some("Wrong client")
    );
    assert_eq!(w.count("bank_matches").await, 2);
    let again = w.link(input(id, split())).await.unwrap();
    assert_eq!(again.payment_ids.len(), 4);
    assert_eq!(w.status(first).await, pair("0.00", "settled"));
    let trail = subject_trail(w.db(), w.org, SubjectType::BankTransaction, id)
        .await
        .unwrap();
    let commands: Vec<&str> = trail.iter().map(|e| e.entry.command.as_str()).collect();
    assert_eq!(
        commands,
        [
            "bank.match_transaction",
            "bank.reopen_transaction",
            "bank.match_transaction"
        ]
    );
    assert!(trail.iter().all(|e| e.entry.actor_kind == "human"));
    let voids = w.commands().await;
    let voided = voids.iter().filter(|c| c.0 == "payments.void").count();
    assert_eq!(voided, 2);
    w.unlink(reason(id, "Again wrong")).await.unwrap();
    let voids = w.commands().await;
    let voided = voids.iter().filter(|c| c.0 == "payments.void").count();
    assert_eq!(voided, 4);
    assert_eq!(w.status(second).await, pair("200.00", "open"));
    w.drop().await;
}

#[tokio::test]
async fn auto_match_links_only_single_exact_suggestions() {
    let w = World::new().await;
    let invoice = w.invoice(0, "F-2026-0001", "100.00").await;
    w.imported(1, "F-2026-0002", "50.00").await;
    w.imported(1, "F-2026-0003", "30.00").await;
    w.imported(1, "F-2026-0004", "30.00").await;
    let mut future = with_tx(credit("50.00"), paying("F-2026-0002"));
    future.booking = "<Dt>2999-01-01</Dt>".into();
    let entries = vec![
        with_tx(credit("121.00"), paying("F-2026-0001")),
        credit("10.00"),
        future,
        with_tx(credit("121.00"), paying("F-2026-0001 again")),
        with_tx(credit("30.00"), paying("F-2026-0003 F-2026-0004")),
    ];
    let xml = document(Version::V02, &[statement("S-1", entries)]);
    let imported = w.import(&xml).await.unwrap();
    let statement_id = imported.statements[0].id;
    assert_eq!(imported.statements[0].exact_matches, 3);
    let ids = w.transactions().await;
    let result = auto_match(w.db(), w.actor(), w.org, OWNER, statement_id)
        .await
        .unwrap();
    let skipped = SkippedTransaction {
        transaction_id: ids[2],
        code: "validation_failed".into(),
    };
    let expected = AutoMatchResult {
        matched: vec![ids[0]],
        skipped: vec![skipped],
    };
    assert_eq!(result, expected);
    assert_eq!(w.status(invoice).await, pair("0.00", "settled"));
    let again = auto_match(w.db(), w.actor(), w.org, OWNER, statement_id).await;
    assert!(again.unwrap().matched.is_empty());
    let unknown = auto_match(w.db(), w.actor(), w.org, OWNER, Uuid::from_u128(1)).await;
    assert_eq!(unknown, Err(AppError::NotFound));
    let elsewhere = auto_match(w.db(), w.actor(), w.other, OWNER, statement_id).await;
    assert_eq!(elsewhere, Err(AppError::NotFound));
    let member = MembershipRole::Member;
    let denied = auto_match(w.db(), w.actor(), w.org, member, statement_id).await;
    assert_eq!(denied.unwrap_err().code(), "permission_denied");
    w.drop().await;
}

#[tokio::test]
async fn listing_statements_and_transactions() {
    let w = World::new().await;
    let invoice = w.imported(0, "IMP-1", "7.00").await;
    let mut first = statement("S-1", vec![credit("7.00")]);
    first.balances = vec![balance("OPBD", "0", "CRDT"), balance("CLBD", "7", "CRDT")];
    let older = document(Version::V02, &[first]);
    w.import(&older).await.unwrap();
    let mut late = credit("1.00");
    late.booking = "<Dt>2026-01-20</Dt>".into();
    let entries = vec![late, credit("2.00"), credit("3.00")];
    let newer = document(Version::V08, &[statement("S-2", entries)]);
    w.import(&newer).await.unwrap();
    let ids = w.transactions().await;
    w.link(input(ids[0], vec![allocation(invoice, "7.00")]))
        .await
        .unwrap();
    let ignore = IgnoreTransaction {
        transaction_id: ids[2],
        reason: "Fee".into(),
    };
    w.run(ignore).await.unwrap();
    let statements = list_statements(w.db(), w.org).await.unwrap();
    let found: Vec<(&str, i64, i64, i64)> = statements
        .iter()
        .map(|s| {
            let counts = &s.counts;
            (
                s.statement_ref.as_str(),
                counts.unmatched,
                counts.matched,
                counts.ignored,
            )
        })
        .collect();
    assert_eq!(found, [("S-2", 2, 0, 1), ("S-1", 0, 1, 0)]);
    assert_eq!(statements[0].imported_by, w.user);
    assert_eq!(statements[0].opening_balance, None);
    assert_eq!(statements[1].opening_balance.as_deref(), Some("0.00"));
    assert_eq!(statements[1].closing_balance.as_deref(), Some("7.00"));
    assert_eq!(list_statements(w.db(), w.other).await.unwrap(), []);
    let all = list_transactions(w.db(), w.org, TransactionsQuery::default())
        .await
        .unwrap();
    assert_eq!(all.count, 4);
    let order: Vec<Uuid> = all.items.iter().map(|t| t.id).collect();
    assert_eq!(order, [ids[0], ids[2], ids[3], ids[1]]);
    assert_eq!(all.items[0].payment_ids.len(), 1);
    assert_eq!(all.items[0].amount, "7.00");
    assert_eq!(all.items[1].suggestions, []);
    assert_eq!(all.items[3].booking_date, "2026-01-20");
    let query = TransactionsQuery {
        status: Some("unmatched".into()),
        statement_id: Some(statements[0].id),
        limit: Some(1),
        offset: Some(1),
    };
    let page = list_transactions(w.db(), w.org, query).await.unwrap();
    assert_eq!(page.count, 2);
    let paged: Vec<Uuid> = page.items.iter().map(|t| t.id).collect();
    assert_eq!(paged, [ids[1]]);
    let bad = TransactionsQuery {
        status: Some("open".into()),
        ..TransactionsQuery::default()
    };
    let error = list_transactions(w.db(), w.org, bad).await.unwrap_err();
    assert_eq!(error.code(), "invalid_status");
    assert_eq!(error.status_code(), 400);
    w.drop().await;
}
