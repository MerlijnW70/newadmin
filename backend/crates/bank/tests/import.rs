#![cfg(test)]

pub mod support;

use bank::commands::sha256_hex;
use bank::model::STATEMENT_ALREADY_IMPORTED;
use bank::{ImportStatement, StatementSummary, TransactionsQuery, list_transactions, open_items};
use commands::execute;
use db::DbError;
use kernel::{AppError, MembershipRole};
use serde_json::{Value, json};
use sqlx::types::Uuid;
use support::{
    ACCOUNT, PAYER, Version, World, balance, credit, debit, document, paying, statement, with_tx,
};

fn conflict() -> AppError {
    AppError::Conflict {
        code: STATEMENT_ALREADY_IMPORTED,
        message: "This bank statement has already been imported".into(),
    }
}

fn file() -> String {
    let paid = with_tx(credit("121.00"), paying("Invoice F-2026-0001"));
    let mut refund = with_tx(debit("10.00"), paying("Other"));
    refund.details[0].creditor = Some(("Fictional Supplier".into(), PAYER.into()));
    let mut stmt = statement("STMT-0001", vec![paid, refund]);
    stmt.balances = vec![
        balance("OPBD", "100.00", "CRDT"),
        balance("CLBD", "211.00", "CRDT"),
    ];
    document(Version::V02, &[stmt])
}

#[tokio::test]
async fn importing_stores_statements_transactions_and_an_audit_row() {
    let w = World::new().await;
    let invoice = w.invoice(0, "F-2026-0001", "100.00").await;
    let xml = file();
    let imported = w.import(&xml).await.unwrap();
    let summary = &imported.statements[0];
    let expected = StatementSummary {
        id: summary.id,
        account_iban: ACCOUNT.into(),
        statement_ref: "STMT-0001".into(),
        from_date: Some("2026-01-01".into()),
        to_date: Some("2026-01-31".into()),
        opening_balance: Some("100.00".into()),
        closing_balance: Some("211.00".into()),
        transactions: 2,
        exact_matches: 1,
    };
    assert_eq!(imported.statements, [expected]);
    let sql = "SELECT position, amount::text, counterparty_name, counterparty_iban, remittance, \
               end_to_end_id, bank_ref, status, to_char(booking_date, 'YYYY-MM-DD') \
               FROM bank_transactions ORDER BY position";
    type Row = (
        i32,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        String,
        String,
    );
    let rows: Vec<Row> = sqlx::query_as(sql).fetch_all(w.db().pool()).await.unwrap();
    let some = |text: &str| Some(text.to_string());
    assert_eq!(
        rows,
        [
            (
                1,
                "121.00".into(),
                some("Fictional Bakery BV"),
                some(PAYER),
                some("Invoice F-2026-0001"),
                some("E2E-0001"),
                some("BANKREF-1"),
                "unmatched".into(),
                "2026-01-15".into()
            ),
            (
                2,
                "-10.00".into(),
                some("Fictional Supplier"),
                some(PAYER),
                some("Other"),
                some("E2E-0001"),
                some("BANKREF-1"),
                "unmatched".into(),
                "2026-01-15".into()
            ),
        ]
    );
    let sql = "SELECT file_sha256, imported_by, opening_balance::text FROM bank_statements";
    let stored: (String, Uuid, String) =
        sqlx::query_as(sql).fetch_one(w.db().pool()).await.unwrap();
    assert_eq!(
        stored,
        (
            sha256_hex(xml.as_bytes()),
            w.user.as_uuid(),
            "100.00".into()
        )
    );
    let sql = "SELECT command, outcome, input::text, subject_type, subject_id FROM audit_log";
    let audit: (String, String, String, Option<String>, Option<Uuid>) =
        sqlx::query_as(sql).fetch_one(w.db().pool()).await.unwrap();
    let input: Value = serde_json::from_str(&audit.2).unwrap();
    let sha = sha256_hex(xml.as_bytes());
    assert_eq!(input["input"], json!({ "sha256": sha, "bytes": xml.len() }));
    assert_eq!(input["output"]["statements"][0]["exact_matches"], 1);
    assert_eq!(
        (audit.0, audit.1, audit.3, audit.4),
        (
            "bank.import_statement".to_string(),
            "ok".to_string(),
            some("bank_statement"),
            Some(summary.id)
        )
    );
    assert_eq!(sha.len(), 64);
    assert_ne!(invoice, summary.id);
    w.drop().await;
}

#[tokio::test]
async fn the_same_file_or_statement_again_is_refused() {
    let w = World::new().await;
    let xml = file();
    w.import(&xml).await.unwrap();
    assert_eq!(w.import(&xml).await, Err(conflict()));
    let same_ref = xml.replace("<MsgId>MSG-0001</MsgId>", "<MsgId>MSG-0002</MsgId>");
    assert_eq!(w.import(&same_ref).await, Err(conflict()));
    let other_ref = same_ref.replace("STMT-0001", "STMT-0002");
    assert_eq!(w.import(&other_ref).await.unwrap().statements.len(), 1);
    let elsewhere = ImportStatement::from_bytes(xml.as_bytes());
    let role = MembershipRole::Owner;
    let other = execute(w.db(), w.actor(), w.other, role, elsewhere).await;
    assert_eq!(other.unwrap().statements[0].transactions, 2);
    assert_eq!(w.count("bank_statements").await, 3);
    let sql = "SELECT outcome, error_code FROM audit_log ORDER BY id";
    let outcomes: Vec<(String, Option<String>)> =
        sqlx::query_as(sql).fetch_all(w.db().pool()).await.unwrap();
    let refused = (
        "error".to_string(),
        Some("statement_already_imported".to_string()),
    );
    assert_eq!(outcomes[1], refused);
    assert_eq!(outcomes[2], refused);
    w.drop().await;
}

#[tokio::test]
async fn a_file_with_two_statements_imports_both_in_order() {
    let w = World::new().await;
    let first = statement("STMT-A", vec![credit("1.00")]);
    let mut second = statement("STMT-B", vec![credit("2.00"), credit("3.00")]);
    second.iban = "DE89370400440532013000".into();
    let imported = w
        .import(&document(Version::V08, &[first, second]))
        .await
        .unwrap();
    let found: Vec<(String, String, usize, usize)> = imported
        .statements
        .iter()
        .map(|s| {
            let pair = (s.statement_ref.clone(), s.account_iban.clone());
            (pair.0, pair.1, s.transactions, s.exact_matches)
        })
        .collect();
    assert_eq!(
        found,
        [
            ("STMT-A".into(), ACCOUNT.into(), 1, 0),
            ("STMT-B".into(), "DE89370400440532013000".into(), 2, 0),
        ]
    );
    let sql = "SELECT subject_id FROM audit_log";
    let subject: Option<Uuid> = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(subject, Some(imported.statements[0].id));
    assert_eq!(w.count("bank_transactions").await, 3);
    w.drop().await;
}

#[tokio::test]
async fn e4_a_failing_second_statement_stores_nothing() {
    let w = World::new().await;
    let first = statement("STMT-A", vec![credit("1.00")]);
    let mut second = statement("STMT-B", vec![credit("2.00")]);
    second.balances = vec![balance("OPBD", "0", "CRDT"), balance("CLBD", "3", "CRDT")];
    let error = w.import(&document(Version::V02, &[first, second])).await;
    let error = error.unwrap_err();
    assert_eq!(error.code(), "balance_mismatch");
    assert_eq!(error.status_code(), 400);
    assert_eq!(w.count("bank_statements").await, 0);
    assert_eq!(w.count("bank_transactions").await, 0);
    let first = statement("STMT-A", vec![credit("1.00")]);
    let dup = statement("STMT-A", vec![credit("1.00")]);
    let error = w.import(&document(Version::V02, &[first, dup])).await;
    assert_eq!(error, Err(conflict()));
    assert_eq!(w.count("bank_statements").await, 0);
    w.drop().await;
}

#[tokio::test]
async fn unreadable_input_is_invalid_camt() {
    let w = World::new().await;
    let broken = ImportStatement {
        xml_base64: "***".into(),
    };
    let error = w.run(broken).await.unwrap_err();
    assert_eq!(error.code(), "invalid_camt");
    let sql = "SELECT input::text FROM audit_log";
    let input: String = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    let input: Value = serde_json::from_str(&input).unwrap();
    assert_eq!(input, json!({ "sha256": sha256_hex(b""), "bytes": 0 }));
    let empty = w.import("").await.unwrap_err();
    assert_eq!(empty.code(), "invalid_camt");
    w.drop().await;
}

#[tokio::test]
async fn open_items_cover_invoices_imports_and_credit_notes() {
    let w = World::new().await;
    let invoice = w.invoice(0, "F-0003", "100.00").await;
    w.credit(invoice, "C-0001", "-10.00").await;
    let imported = w.imported(1, "IMP-0001", "50.00").await;
    let settled = w.invoice(1, "F-0002", "100.00").await;
    w.credit(settled, "C-0000", "-100.00").await;
    let sql = "INSERT INTO documents (organization_id, kind, client_id, locale) \
               SELECT organization_id, 'invoice', id, 'nl' FROM clients WHERE id = $1";
    let query = sqlx::query(sql).bind(w.clients[0]);
    query.execute(w.db().pool()).await.unwrap();
    w.invoice(2, "F-OTHER", "1.00").await;
    let mut tx = w.db().tenant_tx(w.org).await.unwrap();
    let sql = "INSERT INTO payments (organization_id, document_id, amount, paid_on, method, \
               created_by) VALUES ($1, $2, 20, DATE '2026-01-10', 'cash', $3)";
    let query = sqlx::query(sql)
        .bind(w.org.as_uuid())
        .bind(imported)
        .bind(w.user.as_uuid());
    query.execute(tx.conn()).await.unwrap();
    let open = open_items(tx.conn()).await.unwrap();
    tx.commit().await.unwrap();
    let found: Vec<(String, String, i64)> = open
        .iter()
        .map(|item| {
            (
                item.number.clone(),
                item.client_name.clone(),
                item.outstanding,
            )
        })
        .collect();
    let bakery = "Fictional Bakery B.V.".to_string();
    let studio = "Fictional Studio".to_string();
    assert_eq!(
        found,
        [
            ("F-0003".into(), bakery, 10890),
            ("IMP-0001".into(), studio, 3000),
        ]
    );
    assert_eq!(open[0].document_id, invoice);
    w.drop().await;
}

#[tokio::test]
async fn imported_transactions_only_change_their_decision() {
    let w = World::new().await;
    w.import(&file()).await.unwrap();
    let mut tx = w.db().tenant_tx(w.org).await.unwrap();
    let sql = "UPDATE bank_transactions SET amount = 1 WHERE position = 1";
    let error = sqlx::query(sql).execute(tx.conn()).await.unwrap_err();
    assert!(matches!(DbError::from(error), DbError::Immutable(_)));
    tx.rollback().await.unwrap();
    let mut tx = w.db().tenant_tx(w.org).await.unwrap();
    let sql = "UPDATE bank_transactions SET status = 'ignored', ignore_reason = 'x', \
               decided_by = $1, decided_at = now() WHERE position = 1";
    let query = sqlx::query(sql).bind(w.user.as_uuid());
    assert_eq!(query.execute(tx.conn()).await.unwrap().rows_affected(), 1);
    let sql = "DELETE FROM bank_statements";
    let error = sqlx::query(sql).execute(tx.conn()).await.unwrap_err();
    let code = error.as_database_error().and_then(|e| e.code());
    assert_eq!(code.as_deref(), Some("42501"));
    tx.rollback().await.unwrap();
    let mut tx = w.db().system_tx().await.unwrap();
    let error = sqlx::query(sql).execute(tx.conn()).await.unwrap_err();
    assert!(matches!(DbError::from(error), DbError::Immutable(_)));
    tx.rollback().await.unwrap();
    let count = "SELECT count(*) FROM bank_statements";
    let kept: i64 = sqlx::query_scalar(count)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(kept, 1);
    let mut tx = w.db().tenant_tx(w.other).await.unwrap();
    let sql = "SELECT count(*) FROM bank_transactions";
    let seen: i64 = sqlx::query_scalar(sql).fetch_one(tx.conn()).await.unwrap();
    assert_eq!(seen, 0);
    tx.commit().await.unwrap();
    w.drop().await;
}

#[tokio::test]
async fn e3_a_credit_note_refund_stays_unmatched_without_suggestions() {
    let w = World::new().await;
    let invoice = w.invoice(0, "F-2026-0001", "100.00").await;
    w.credit(invoice, "C-2026-0001", "-100.00").await;
    let refund = with_tx(debit("121.00"), paying("Refund credit note C-2026-0001"));
    let xml = document(Version::V02, &[statement("S-1", vec![refund])]);
    let imported = w.import(&xml).await.unwrap();
    assert_eq!(imported.statements[0].exact_matches, 0);
    let page = list_transactions(w.db(), w.org, TransactionsQuery::default())
        .await
        .unwrap();
    let item = &page.items[0];
    assert_eq!(item.amount, "-121.00");
    assert_eq!(item.status, "unmatched");
    assert_eq!(item.suggestions, []);
    assert!(!item.auto_matchable);
    w.drop().await;
}
