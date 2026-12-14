#![cfg(test)]

use db::{Db, TestDb};
use inbox::checks::IBAN;
use inbox::store::{
    Body, INVALID, InboxRow, MANUAL, PENDING_EXTRACTION, PEPPOL, RECEIVED, UBL, UPLOAD, Uploaded,
    insert, sha256, sha256_bytes,
};
use inbox::ubl_read::XML_INVALID;
use inbox::upload::hex;
use inbox::{
    Arrival, InboxQuery, InboxStatus, NewInboxDocument, ReadLine, get_inbox_document, inbox_file,
    inbox_raw, list_inbox, read_document, receive, store,
};
use kernel::{AppError, TenantId, UserId};
use serde_json::{Value, json};
use uuid::Uuid;

const INVOICE_XML: &str = include_str!("fixtures/supplier-invoice.xml");
const PDF: &[u8] = include_bytes!("fixtures/tiny.pdf");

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
            failures: vec![IBAN],
        },
    }
}

async fn events(db: &Db) -> Vec<(Uuid, String, Value)> {
    let sql = "SELECT tenant_id, topic, payload FROM outbox_events ORDER BY seq, id";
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
    assert_eq!(stored.error_code.as_deref(), Some(XML_INVALID.as_str()));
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
        Some(XML_INVALID.as_str())
    );
    let fine = list_inbox(db, alpha, query(Some(InboxStatus::Received), None, None));
    let fine = fine.await.unwrap();
    assert_eq!(fine.documents.len(), 3);
    let summary = &fine.documents[0];
    assert_eq!(summary.number.as_deref(), Some("SUP-2026-0101"));
    assert_eq!(summary.payable_cents, Some(30311));
    assert_eq!(summary.check_failures, ["inbox_check_iban"]);
    let unknown = Some(kernel::page::encode_cursor(Uuid::new_v4(), ""));
    let refused = list_inbox(db, alpha, query(None, None, unknown)).await;
    assert_eq!(refused.unwrap_err().code(), "invalid_cursor");
    let garbage = list_inbox(db, alpha, query(None, None, Some("%%".into()))).await;
    assert_eq!(garbage.unwrap_err().code(), "invalid_cursor");
    test_db.drop_db().await.unwrap();
}

fn upload_row<'a>(external_id: &'a str, arrival: &'a Arrival<'a>, user: UserId) -> InboxRow<'a> {
    InboxRow {
        source: UPLOAD,
        external_id,
        body: Body::Bytes(PDF),
        uploaded: Some(Uploaded {
            content_type: "application/pdf",
            file_name: "scan.pdf",
            uploaded_by: user,
        }),
        arrival,
    }
}

async fn user(db: &Db) -> UserId {
    let sql = "INSERT INTO users (email, display_name) VALUES ($1, $1) RETURNING id";
    let id: Uuid = sqlx::query_scalar(sql)
        .bind("ann@example.com")
        .fetch_one(db.pool())
        .await
        .unwrap();
    UserId::from_uuid(id)
}

#[tokio::test]
async fn r1_the_hash_of_the_bytes_is_the_external_id() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let (alpha, beta) = tenants(db).await;
    let ann = user(db).await;
    let external_id = hex(&sha256_bytes(PDF));
    assert_eq!(external_id.len(), 64);
    assert_eq!(external_id, external_id.to_lowercase());
    let pending = Arrival::Pending;
    let row = upload_row(&external_id, &pending, ann);
    let mut tx = db.tenant_tx(alpha).await.unwrap();
    let id = insert(tx.conn(), alpha, &row).await.unwrap().unwrap();
    assert_eq!(insert(tx.conn(), alpha, &row).await.unwrap(), None);
    tx.commit().await.unwrap();
    let sql = "SELECT external_id, raw_sha256, raw IS NULL, file, content_type, file_name, \
               uploaded_by, status FROM inbox_documents WHERE id = $1";
    type Row = (String, Vec<u8>, bool, Vec<u8>, String, String, Uuid, String);
    let stored: Row = sqlx::query_as(sql)
        .bind(id)
        .fetch_one(db.pool())
        .await
        .unwrap();
    let expected = (
        external_id.clone(),
        sha256_bytes(PDF),
        true,
        PDF.to_vec(),
        "application/pdf".to_string(),
        "scan.pdf".to_string(),
        ann.as_uuid(),
        PENDING_EXTRACTION.to_string(),
    );
    assert_eq!(stored, expected);
    assert_eq!(events(db).await, Vec::new());
    let mut tx = db.tenant_tx(beta).await.unwrap();
    let theirs = insert(tx.conn(), beta, &row).await.unwrap();
    tx.commit().await.unwrap();
    assert!(theirs.is_some());
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r1_r4_rls_keeps_uploads_apart_and_views_carry_file_fields() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let (alpha, beta) = tenants(db).await;
    let ann = user(db).await;
    let external_id = hex(&sha256_bytes(PDF));
    let pending = Arrival::Pending;
    let row = upload_row(&external_id, &pending, ann);
    let mut tx = db.tenant_tx(alpha).await.unwrap();
    let id = insert(tx.conn(), alpha, &row).await.unwrap().unwrap();
    tx.commit().await.unwrap();
    let mut tx = db.tenant_tx(beta).await.unwrap();
    assert!(insert(tx.conn(), alpha, &row).await.is_err());
    tx.rollback().await.unwrap();
    assert_eq!(inbox_file(db, beta, id).await, Err(AppError::NotFound));
    assert_eq!(
        get_inbox_document(db, beta, id).await,
        Err(AppError::NotFound)
    );
    let beta_page = list_inbox(db, beta, InboxQuery::default()).await.unwrap();
    assert_eq!(beta_page.documents, []);
    let document = read_document(INVOICE_XML).unwrap();
    receive(db, alpha, &received("p.xml", &document))
        .await
        .unwrap();
    let query = InboxQuery {
        status: Some(InboxStatus::PendingExtraction),
        ..InboxQuery::default()
    };
    let pending_page = list_inbox(db, alpha, query).await.unwrap();
    assert_eq!(pending_page.documents.len(), 1);
    let summary = &pending_page.documents[0];
    assert_eq!(summary.id, id);
    assert_eq!(summary.status, "pending_extraction");
    assert_eq!(summary.content_type.as_deref(), Some("application/pdf"));
    assert_eq!(summary.file_name.as_deref(), Some("scan.pdf"));
    assert_eq!(summary.size, i64::try_from(PDF.len()).unwrap());
    let all = list_inbox(db, alpha, InboxQuery::default()).await.unwrap();
    let peppol = all
        .documents
        .iter()
        .find(|row| row.source == "peppol")
        .unwrap();
    assert_eq!(
        (peppol.content_type.as_deref(), peppol.file_name.as_deref()),
        (None, None)
    );
    assert_eq!(peppol.size, i64::try_from(INVOICE_XML.len()).unwrap());
    assert_eq!(
        inbox_file(db, alpha, peppol.id).await,
        Err(AppError::NotFound)
    );
    test_db.drop_db().await.unwrap();
}

async fn fields_probe(
    db: &Db,
    tenant: TenantId,
    status: &str,
    source: Option<&str>,
) -> Option<String> {
    let error_code = (status == INVALID).then_some(XML_INVALID.as_str());
    let sql = "INSERT INTO inbox_documents (tenant_id, source, external_id, raw, raw_sha256, \
               status, error_code, fields_source) \
               VALUES ($1, $2, gen_random_uuid()::text, $3, $4, $5, $6, $7)";
    let inserted = sqlx::query(sql)
        .bind(tenant.as_uuid())
        .bind(PEPPOL)
        .bind("<a/>")
        .bind(sha256("<a/>"))
        .bind(status)
        .bind(error_code)
        .bind(source)
        .execute(db.pool())
        .await;
    inserted.err().map(|error| {
        let constraint = error.as_database_error().and_then(|db| db.constraint());
        constraint.map_or_else(|| error.to_string(), str::to_string)
    })
}

const FIELD_CHECKS: [(&str, Option<&str>, Option<&str>); 10] = [
    (RECEIVED, Some(UBL), None),
    (RECEIVED, Some(MANUAL), None),
    (RECEIVED, Some("ai"), None),
    (RECEIVED, None, Some("received_fields")),
    (RECEIVED, Some("ocr"), Some("fields_source")),
    (RECEIVED, Some("UBL"), Some("fields_source")),
    (INVALID, Some(UBL), None),
    (INVALID, None, None),
    (PENDING_EXTRACTION, None, None),
    (PENDING_EXTRACTION, Some(""), Some("fields_source")),
];

#[tokio::test]
async fn r1_fields_source_is_known_and_set_on_every_received_row() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let (alpha, beta) = tenants(db).await;
    assert_eq!((UBL, MANUAL), ("ubl", "manual"));
    for (index, (status, source, expected)) in FIELD_CHECKS.into_iter().enumerate() {
        let refused = fields_probe(db, beta, status, source).await;
        let expected = expected.map(|name| format!("inbox_documents_{name}_check"));
        assert_eq!(refused, expected, "case {index}");
    }
    let document = read_document(INVOICE_XML).unwrap();
    let id = receive(db, alpha, &received("ubl.xml", &document))
        .await
        .unwrap()
        .unwrap();
    let stored = get_inbox_document(db, alpha, id).await.unwrap();
    assert_eq!(stored.fields_source.as_deref(), Some("ubl"));
    let broken = NewInboxDocument {
        source: PEPPOL,
        external_id: "broken.xml",
        raw: "<Invoice>",
        arrival: Arrival::Invalid { code: XML_INVALID },
    };
    let id = receive(db, alpha, &broken).await.unwrap().unwrap();
    let stored = get_inbox_document(db, alpha, id).await.unwrap();
    assert_eq!(stored.fields_source.as_deref(), Some("ubl"));
    let page = list_inbox(db, alpha, InboxQuery::default()).await.unwrap();
    let sources: Vec<Option<&str>> = page
        .documents
        .iter()
        .map(|row| row.fields_source.as_deref())
        .collect();
    assert_eq!(sources, [Some("ubl"), Some("ubl")]);
    test_db.drop_db().await.unwrap();
}
