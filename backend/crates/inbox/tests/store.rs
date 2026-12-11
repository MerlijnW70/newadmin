#![cfg(test)]

use db::{Db, TestDb};
use inbox::store::{INVALID, PEPPOL, RECEIVED, sha256};
use inbox::ubl_read::XML_INVALID;
use inbox::{
    Arrival, InboxQuery, InboxStatus, NewInboxDocument, ReadLine, get_inbox_document, inbox_raw,
    list_inbox, read_document, receive, store,
};
use kernel::{AppError, TenantId};
use serde_json::{Value, json};
use uuid::Uuid;

const INVOICE_XML: &str = include_str!("fixtures/supplier-invoice.xml");

async fn tenants(db: &Db) -> (TenantId, TenantId) {
    let mut ids = Vec::new();
    for slug in ["alpha", "beta"] {
        let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
        let id: Uuid = sqlx::query_scalar(sql)
            .bind(slug)
            .fetch_one(db.pool())
            .await
            .unwrap();
        ids.push(TenantId::from_uuid(id));
    }
    (ids[0], ids[1])
}

fn received<'a>(external_id: &'a str, document: &'a inbox::ReadDocument) -> NewInboxDocument<'a> {
    NewInboxDocument {
        source: PEPPOL,
        external_id,
        raw: INVOICE_XML,
        arrival: Arrival::Read {
            document,
            failures: vec!["inbox_check_iban"],
        },
    }
}

async fn events(db: &Db) -> Vec<(Uuid, String, Value)> {
    let sql = "SELECT tenant_id, topic, payload FROM outbox_events ORDER BY created_at, id";
    sqlx::query_as(sql).fetch_all(db.pool()).await.unwrap()
}

async fn rows(db: &Db) -> i64 {
    let sql = "SELECT count(*) FROM inbox_documents";
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

#[test]
fn r5_status_and_source_names_are_fixed() {
    assert_eq!(
        [PEPPOL, RECEIVED, INVALID],
        ["peppol", "received", "invalid"]
    );
    assert_eq!(InboxStatus::Received.as_str(), RECEIVED);
    assert_eq!(InboxStatus::Invalid.as_str(), INVALID);
    assert_eq!(sha256("").len(), 32);
}

#[tokio::test]
async fn r5_r6_a_received_document_is_stored_with_every_field() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let (alpha, _) = tenants(db).await;
    let document = read_document(INVOICE_XML).unwrap();
    let id = receive(db, alpha, &received("m-1.xml", &document))
        .await
        .unwrap()
        .unwrap();
    let stored = get_inbox_document(db, alpha, id).await.unwrap();
    assert_eq!(stored.id, id);
    assert_eq!(stored.source, "peppol");
    assert_eq!(stored.external_id, "m-1.xml");
    assert_eq!(stored.status, "received");
    assert_eq!(stored.error_code, None);
    assert_eq!(stored.check_failures, ["inbox_check_iban"]);
    assert_eq!(stored.kind.as_deref(), Some("invoice"));
    assert_eq!(stored.number.as_deref(), Some("SUP-2026-0101"));
    assert_eq!(stored.issue_date.as_deref(), Some("2026-03-02"));
    assert_eq!(stored.due_date.as_deref(), Some("2026-04-01"));
    assert_eq!(stored.currency.as_deref(), Some("EUR"));
    assert_eq!(
        stored.supplier_name.as_deref(),
        Some("Fictional Supplier BV")
    );
    assert_eq!(stored.supplier_vat.as_deref(), Some("BE0123456749"));
    assert_eq!(stored.supplier_coc.as_deref(), Some("0123456749"));
    assert_eq!(stored.sender_scheme.as_deref(), Some("9925"));
    assert_eq!(stored.sender_value.as_deref(), Some("BE0123456749"));
    assert_eq!(stored.payee_iban.as_deref(), Some("BE68539007547034"));
    let amounts = [
        stored.tax_exclusive_cents,
        stored.tax_cents,
        stored.tax_inclusive_cents,
        stored.payable_cents,
    ];
    assert_eq!(amounts, [Some(25050), Some(5261), Some(30311), Some(30311)]);
    assert_eq!(stored.lines, document.lines);
    assert!(stored.received_at.ends_with('Z'), "{}", stored.received_at);
    assert_eq!(inbox_raw(db, alpha, id).await.unwrap(), INVOICE_XML);
    let sql = "SELECT raw_sha256 FROM inbox_documents WHERE id = $1";
    let digest: Vec<u8> = sqlx::query_scalar(sql)
        .bind(id)
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(digest, sha256(INVOICE_XML));
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r6_an_invalid_document_keeps_only_its_code() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let (alpha, _) = tenants(db).await;
    let new = NewInboxDocument {
        source: PEPPOL,
        external_id: "broken.xml",
        raw: "<Invoice>",
        arrival: Arrival::Invalid { code: XML_INVALID },
    };
    let id = receive(db, alpha, &new).await.unwrap().unwrap();
    let stored = get_inbox_document(db, alpha, id).await.unwrap();
    assert_eq!(stored.status, "invalid");
    assert_eq!(stored.error_code.as_deref(), Some(XML_INVALID));
    assert_eq!(stored.check_failures, Vec::<String>::new());
    assert_eq!(stored.lines, Vec::<ReadLine>::new());
    let empty = [
        stored.kind,
        stored.number,
        stored.issue_date,
        stored.currency,
    ];
    assert_eq!(empty, [None, None, None, None]);
    assert_eq!([stored.supplier_name, stored.sender_value], [None, None]);
    assert_eq!([stored.tax_cents, stored.payable_cents], [None, None]);
    assert_eq!(inbox_raw(db, alpha, id).await.unwrap(), "<Invoice>");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r6_a_duplicate_external_id_is_a_no_op() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let (alpha, beta) = tenants(db).await;
    let document = read_document(INVOICE_XML).unwrap();
    let new = received("same.xml", &document);
    let first = receive(db, alpha, &new).await.unwrap().unwrap();
    assert_eq!(receive(db, alpha, &new).await.unwrap(), None);
    assert_eq!(rows(db).await, 1);
    assert_eq!(events(db).await.len(), 1);
    let other = receive(db, beta, &new).await.unwrap().unwrap();
    assert_ne!(other, first);
    let renamed = received("other.xml", &document);
    let e3 = receive(db, alpha, &renamed).await.unwrap().unwrap();
    assert_ne!(e3, first);
    assert_eq!(rows(db).await, 3);
    assert_eq!(events(db).await.len(), 3);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r6_the_event_is_emitted_in_the_same_transaction() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let (alpha, _) = tenants(db).await;
    let document = read_document(INVOICE_XML).unwrap();
    let new = received("tx.xml", &document);
    let mut tx = db.tenant_tx(alpha).await.unwrap();
    let id = store(tx.conn(), alpha, &new).await.unwrap().unwrap();
    tx.rollback().await.unwrap();
    assert_eq!(rows(db).await, 0);
    assert_eq!(events(db).await, Vec::new());
    let mut tx = db.tenant_tx(alpha).await.unwrap();
    let id_again = store(tx.conn(), alpha, &new).await.unwrap().unwrap();
    assert_ne!(id_again, id);
    tx.commit().await.unwrap();
    let expected = vec![(
        alpha.as_uuid(),
        "inbox.document_received".to_string(),
        json!({ "inbox_id": id_again }),
    )];
    assert_eq!(events(db).await, expected);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5_rls_keeps_tenants_apart() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let (alpha, beta) = tenants(db).await;
    let document = read_document(INVOICE_XML).unwrap();
    let id = receive(db, alpha, &received("a.xml", &document))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        get_inbox_document(db, beta, id).await,
        Err(AppError::NotFound)
    );
    assert_eq!(inbox_raw(db, beta, id).await, Err(AppError::NotFound));
    let beta_page = list_inbox(db, beta, InboxQuery::default()).await.unwrap();
    assert_eq!(beta_page.documents.len(), 0);
    let alpha_page = list_inbox(db, alpha, InboxQuery::default()).await.unwrap();
    assert_eq!(alpha_page.documents.len(), 1);
    let mut tx = db.tenant_tx(beta).await.unwrap();
    let spoofed = store(tx.conn(), alpha, &received("b.xml", &document)).await;
    assert!(spoofed.is_err());
    tx.rollback().await.unwrap();
    let sql = "SELECT count(*) FROM peppol_unroutable";
    let mut tx = db.tenant_tx(alpha).await.unwrap();
    let hidden = sqlx::query_scalar::<_, i64>(sql).fetch_one(tx.conn()).await;
    assert!(hidden.is_err());
    tx.rollback().await.unwrap();
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r7_lists_page_newest_first_and_filter_by_status() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let (alpha, _) = tenants(db).await;
    let document = read_document(INVOICE_XML).unwrap();
    let mut ids = Vec::new();
    for name in ["1.xml", "2.xml", "3.xml"] {
        ids.push(
            receive(db, alpha, &received(name, &document))
                .await
                .unwrap()
                .unwrap(),
        );
    }
    let broken = NewInboxDocument {
        source: PEPPOL,
        external_id: "4.xml",
        raw: "x",
        arrival: Arrival::Invalid { code: XML_INVALID },
    };
    ids.push(receive(db, alpha, &broken).await.unwrap().unwrap());
    let query = |status, limit, cursor| InboxQuery {
        status,
        limit,
        cursor,
    };
    let first = list_inbox(db, alpha, query(None, Some(3), None))
        .await
        .unwrap();
    let listed: Vec<Uuid> = first.documents.iter().map(|row| row.id).collect();
    assert_eq!(listed, [ids[3], ids[2], ids[1]]);
    let next = first.next_cursor.clone();
    let rest = list_inbox(db, alpha, query(None, Some(3), next))
        .await
        .unwrap();
    let listed: Vec<Uuid> = rest.documents.iter().map(|row| row.id).collect();
    assert_eq!(listed, [ids[0]]);
    assert_eq!(rest.next_cursor, None);
    let invalid = list_inbox(db, alpha, query(Some(InboxStatus::Invalid), None, None));
    let invalid = invalid.await.unwrap();
    assert_eq!(invalid.documents.len(), 1);
    assert_eq!(
        invalid.documents[0].error_code.as_deref(),
        Some(XML_INVALID)
    );
    let fine = list_inbox(db, alpha, query(Some(InboxStatus::Received), None, None));
    let fine = fine.await.unwrap();
    assert_eq!(fine.documents.len(), 3);
    let summary = &fine.documents[0];
    assert_eq!(summary.number.as_deref(), Some("SUP-2026-0101"));
    assert_eq!(summary.payable_cents, Some(30311));
    assert_eq!(summary.check_failures, ["inbox_check_iban"]);
    let unknown = Some(documents::query::encode_cursor(Uuid::new_v4()));
    let refused = list_inbox(db, alpha, query(None, None, unknown)).await;
    assert_eq!(refused.unwrap_err().code(), "invalid_cursor");
    let garbage = list_inbox(db, alpha, query(None, None, Some("%%".into()))).await;
    assert_eq!(garbage.unwrap_err().code(), "invalid_cursor");
    test_db.drop_db().await.unwrap();
}
