#![cfg(test)]

use commands::execute;
use db::{Db, TestDb};
use inbox::store::{
    Body, INVALID, NewInboxDocument, PENDING_EXTRACTION, PEPPOL, UPLOAD, sha256, sha256_bytes,
};
use inbox::ubl_read::{AMOUNT_INVALID, XML_INVALID};
use inbox::upload::{
    CUSTOMER_MISMATCH, DUPLICATE, FILE_EMPTY, FILE_NAME_MISSING, FILE_TYPE_UNSUPPORTED,
    MAX_FILE_NAME, UPLOAD_COMMAND, file_name, hex, is_customer, percent_decode,
};
use inbox::{
    Arrival, InboxDocument, InboxStatus, UploadInboxDocument, inbox_file, inbox_raw, read_document,
    receive,
};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole, TenantId, UserId};
use serde_json::{Value, json};
use uuid::Uuid;

const INVOICE_XML: &str = include_str!("fixtures/supplier-invoice.xml");
const PDF: &[u8] = include_bytes!("fixtures/tiny.pdf");
const PNG: &[u8] = include_bytes!("fixtures/tiny.png");
const JPEG: &[u8] = include_bytes!("fixtures/tiny.jpg");

struct World {
    test_db: TestDb,
    tenant: TenantId,
    user: UserId,
}

impl World {
    async fn new(coc: &str) -> World {
        let test_db = TestDb::create().await.unwrap();
        let tenant = organization(test_db.db(), "alpha", coc).await;
        let sql = "INSERT INTO users (email, display_name) VALUES ($1, $1) RETURNING id";
        let user: Uuid = sqlx::query_scalar(sql)
            .bind("ann@example.com")
            .fetch_one(test_db.db().pool())
            .await
            .unwrap();
        World {
            test_db,
            tenant,
            user: UserId::from_uuid(user),
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn upload_to(
        &self,
        tenant: TenantId,
        name: &str,
        bytes: &[u8],
    ) -> AppResult<InboxDocument> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        let command = UploadInboxDocument::new(Some(name.to_string()), bytes.to_vec());
        execute(self.db(), actor, tenant, MembershipRole::Member, command).await
    }

    async fn upload(&self, name: &str, bytes: &[u8]) -> AppResult<InboxDocument> {
        self.upload_to(self.tenant, name, bytes).await
    }

    async fn audits(&self) -> Vec<(String, String, Option<String>, Value)> {
        let sql = "SELECT command, outcome, error_code, input FROM audit_log ORDER BY id";
        sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap()
    }

    async fn events(&self) -> Vec<(String, Value, bool)> {
        let sql = "SELECT topic, payload, audit_id IS NOT NULL FROM outbox_events ORDER BY id";
        sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap()
    }

    async fn uploaded_by(&self, id: Uuid) -> Option<Uuid> {
        let sql = "SELECT uploaded_by FROM inbox_documents WHERE id = $1";
        let found = sqlx::query_scalar(sql).bind(id);
        found.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

async fn organization(db: &Db, slug: &str, coc: &str) -> TenantId {
    let sql = "INSERT INTO organizations (name, slug, coc_number) VALUES ($1, $1, $2) RETURNING id";
    let id: Uuid = sqlx::query_scalar(sql)
        .bind(slug)
        .bind(coc)
        .fetch_one(db.pool())
        .await
        .unwrap();
    TenantId::from_uuid(id)
}

fn digest(bytes: &[u8]) -> String {
    hex(&sha256_bytes(bytes))
}

#[tokio::test]
async fn r3_xml_is_read_at_once_and_received() {
    let w = World::new("12345678").await;
    let stored = w
        .upload("invoice.xml", INVOICE_XML.as_bytes())
        .await
        .unwrap();
    assert_eq!(stored.source, "upload");
    assert_eq!(stored.status, "received");
    assert_eq!(stored.error_code, None);
    assert_eq!(stored.check_failures, Vec::<String>::new());
    assert_eq!(stored.number.as_deref(), Some("SUP-2026-0101"));
    assert_eq!(stored.payable_cents, Some(30311));
    assert_eq!(stored.content_type.as_deref(), Some("application/xml"));
    assert_eq!(stored.file_name.as_deref(), Some("invoice.xml"));
    assert_eq!(stored.size, i64::try_from(INVOICE_XML.len()).unwrap());
    assert_eq!(stored.external_id, digest(INVOICE_XML.as_bytes()));
    assert_eq!(
        inbox_raw(w.db(), w.tenant, stored.id).await.unwrap(),
        INVOICE_XML
    );
    let file = inbox_file(w.db(), w.tenant, stored.id).await.unwrap();
    assert_eq!(file.bytes, INVOICE_XML.as_bytes());
    assert_eq!(file.content_type, "application/xml");
    assert_eq!(file.file_name, "invoice.xml");
    assert_eq!(w.uploaded_by(stored.id).await, Some(w.user.as_uuid()));
    let audit_input = json!({
        "file_name": "invoice.xml",
        "content_type": "application/xml",
        "size": INVOICE_XML.len(),
        "sha256": digest(INVOICE_XML.as_bytes()),
    });
    let audits = w.audits().await;
    assert_eq!(
        audits,
        [(
            UPLOAD_COMMAND.to_string(),
            "ok".to_string(),
            None,
            audit_input
        )]
    );
    assert!(!audits[0].3.to_string().contains("SUP-2026-0101"));
    let events = w.events().await;
    let payload = json!({ "inbox_id": stored.id });
    assert_eq!(
        events,
        [("inbox.document_received".to_string(), payload, true)]
    );
    w.drop().await;
}

#[tokio::test]
async fn r3_unreadable_xml_is_stored_as_invalid() {
    let w = World::new("12345678").await;
    let broken = INVOICE_XML.replacen(
        ">303.11</cbc:PayableAmount>",
        ">303.111</cbc:PayableAmount>",
        1,
    );
    let stored = w.upload("broken.xml", broken.as_bytes()).await.unwrap();
    assert_eq!(stored.status, "invalid");
    assert_eq!(stored.error_code.as_deref(), Some(AMOUNT_INVALID.as_str()));
    assert_eq!(stored.content_type.as_deref(), Some("application/xml"));
    assert_eq!(
        inbox_raw(w.db(), w.tenant, stored.id).await.unwrap(),
        broken
    );
    let latin = b"<?xml version=\"1.0\"?><Invoice>caf\xE9</Invoice>";
    let stored = w.upload("latin.xml", latin).await.unwrap();
    assert_eq!(stored.status, "invalid");
    assert_eq!(stored.error_code.as_deref(), Some(XML_INVALID.as_str()));
    assert_eq!(stored.content_type.as_deref(), Some("application/xml"));
    assert_eq!(stored.size, i64::try_from(latin.len()).unwrap());
    let raw = inbox_raw(w.db(), w.tenant, stored.id).await;
    assert_eq!(raw, Err(AppError::NotFound));
    let file = inbox_file(w.db(), w.tenant, stored.id).await.unwrap();
    assert_eq!(file.bytes, latin);
    assert_eq!(w.events().await.len(), 2);
    w.drop().await;
}

#[tokio::test]
async fn r3_a_customer_mismatch_is_flagged_not_rejected() {
    let w = World::new("87654321").await;
    let stored = w
        .upload("invoice.xml", INVOICE_XML.as_bytes())
        .await
        .unwrap();
    assert_eq!(stored.status, "received");
    assert_eq!(stored.check_failures, [CUSTOMER_MISMATCH.as_str()]);
    assert_eq!(CUSTOMER_MISMATCH, "inbox_check_customer_mismatch");
    let fixture = ("0106".to_string(), "12345678".to_string());
    assert!(is_customer(&fixture, Some("12345678"), None));
    assert!(is_customer(
        &fixture,
        Some("12345678"),
        Some("NL000099998B57")
    ));
    assert!(!is_customer(&fixture, Some("87654321"), None));
    assert!(!is_customer(&fixture, None, Some("12345678")));
    assert!(!is_customer(&fixture, None, None));
    let vat = ("9944".to_string(), "nl000099998b57".to_string());
    assert!(is_customer(&vat, Some("87654321"), Some("NL000099998B57")));
    assert!(!is_customer(&vat, Some("NL000099998B57"), None));
    assert!(!is_customer(&vat, None, Some("NL000099998B58")));
    w.drop().await;
}

#[tokio::test]
async fn r3_pdf_and_images_wait_for_extraction() {
    let w = World::new("12345678").await;
    let cases = [
        ("scan.pdf", PDF, "application/pdf"),
        ("photo.png", PNG, "image/png"),
        ("photo.jpg", JPEG, "image/jpeg"),
    ];
    for (name, bytes, content_type) in cases {
        let stored = w.upload(name, bytes).await.unwrap();
        assert_eq!(stored.status, "pending_extraction");
        assert_eq!(stored.error_code, None);
        assert_eq!(stored.check_failures, Vec::<String>::new());
        assert_eq!(stored.number, None);
        assert_eq!(stored.content_type.as_deref(), Some(content_type));
        assert_eq!(stored.file_name.as_deref(), Some(name));
        assert_eq!(stored.size, i64::try_from(bytes.len()).unwrap());
        assert_eq!(stored.external_id, digest(bytes));
        let raw = inbox_raw(w.db(), w.tenant, stored.id).await;
        assert_eq!(raw, Err(AppError::NotFound));
        let file = inbox_file(w.db(), w.tenant, stored.id).await.unwrap();
        assert_eq!(file.bytes, bytes);
        assert_eq!(file.content_type, content_type);
    }
    assert_eq!(w.events().await.len(), 3);
    w.drop().await;
}

#[tokio::test]
async fn r3_a_duplicate_names_the_existing_document() {
    let w = World::new("12345678").await;
    let first = w.upload("scan.pdf", PDF).await.unwrap();
    let again = w.upload("other-name.pdf", PDF).await.unwrap_err();
    assert_eq!(again.code(), DUPLICATE);
    assert_eq!(again.status_code(), 409);
    let message = format!("This file is already in the inbox as {}", first.id);
    assert_eq!(
        again,
        AppError::Conflict {
            code: DUPLICATE,
            message
        }
    );
    assert_eq!(w.events().await.len(), 1);
    let audits = w.audits().await;
    assert_eq!(audits[1].1, "error");
    assert_eq!(audits[1].2.as_deref(), Some(DUPLICATE.as_str()));
    let beta = organization(w.db(), "beta", "12345678").await;
    let theirs = w.upload_to(beta, "scan.pdf", PDF).await.unwrap();
    assert_ne!(theirs.id, first.id);
    w.drop().await;
}

#[tokio::test]
async fn e3_the_same_invoice_via_peppol_and_upload_is_kept_twice() {
    let w = World::new("12345678").await;
    let document = read_document(INVOICE_XML).unwrap();
    let new = NewInboxDocument {
        source: PEPPOL,
        external_id: "message-1",
        raw: INVOICE_XML,
        arrival: Arrival::Read {
            document: &document,
            failures: vec![],
        },
    };
    let peppol = receive(w.db(), w.tenant, &new).await.unwrap().unwrap();
    let uploaded = w
        .upload("invoice.xml", INVOICE_XML.as_bytes())
        .await
        .unwrap();
    assert_ne!(uploaded.id, peppol);
    let file = inbox_file(w.db(), w.tenant, peppol).await;
    assert_eq!(file, Err(AppError::NotFound));
    w.drop().await;
}

#[tokio::test]
async fn r3_e1_the_name_is_reduced_to_its_last_segment() {
    let w = World::new("12345678").await;
    let stored = w.upload("../../x.pdf", PDF).await.unwrap();
    assert_eq!(stored.file_name.as_deref(), Some("x.pdf"));
    let stored = w.upload("C:\\x\\y.pdf", PNG).await.unwrap();
    assert_eq!(stored.file_name.as_deref(), Some("y.pdf"));
    let stored = w
        .upload("%2E%2E%2Fsub%5Cfactuur%20m%C3%A4rz.jpg", JPEG)
        .await;
    assert_eq!(
        stored.unwrap().file_name.as_deref(),
        Some("factuur märz.jpg")
    );
    w.drop().await;
}

#[tokio::test]
async fn r3_empty_files_missing_names_and_unknown_types_are_refused() {
    let w = World::new("12345678").await;
    let empty = w.upload("empty.pdf", b"").await.unwrap_err();
    assert_eq!((empty.status_code(), empty.code()), (400, FILE_EMPTY));
    for name in ["", "   ", "dir/", "a\\"] {
        let missing = w.upload(name, PDF).await.unwrap_err();
        assert_eq!(
            (missing.status_code(), missing.code()),
            (400, FILE_NAME_MISSING)
        );
    }
    let actor = Actor {
        user_id: w.user,
        kind: ActorKind::Human,
    };
    let nameless = UploadInboxDocument::new(None, PDF.to_vec());
    let nameless = execute(w.db(), actor, w.tenant, MembershipRole::Member, nameless).await;
    assert_eq!(nameless.unwrap_err().code(), FILE_NAME_MISSING);
    let text = w.upload("notes.txt", b"Fictional notes").await.unwrap_err();
    assert_eq!(
        text,
        AppError::Unsupported {
            code: FILE_TYPE_UNSUPPORTED
        }
    );
    assert_eq!(FILE_TYPE_UNSUPPORTED, "inbox_file_type_unsupported");
    let reader = UploadInboxDocument::new(Some("scan.pdf".into()), PDF.to_vec());
    let denied = execute(w.db(), actor, w.tenant, MembershipRole::ReadOnly, reader).await;
    assert_eq!(denied.unwrap_err().status_code(), 403);
    let sql = "SELECT count(*) FROM inbox_documents";
    let rows: i64 = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(rows, 0);
    assert_eq!(w.events().await, []);
    w.drop().await;
}

#[test]
fn r3_names_are_percent_decoded_trimmed_and_bounded() {
    assert_eq!(percent_decode("a%20b"), "a b");
    assert_eq!(percent_decode("%41%62"), "Ab");
    assert_eq!(percent_decode("%C3%A9"), "é");
    assert_eq!(percent_decode("100%"), "100%");
    assert_eq!(percent_decode("%4"), "%4");
    assert_eq!(percent_decode("%zz%4g"), "%zz%4g");
    assert_eq!(percent_decode("%+1"), "%+1");
    assert_eq!(percent_decode("x%2"), "x%2");
    assert_eq!(percent_decode("%%41"), "%A");
    assert_eq!(percent_decode("%ff"), "\u{FFFD}");
    assert_eq!(file_name(" a.pdf "), Some("a.pdf".into()));
    assert_eq!(file_name("a/b\\c.pdf"), Some("c.pdf".into()));
    assert_eq!(file_name("%2F"), None);
    let long = format!("{}.pdf", "é".repeat(300));
    let kept = file_name(&long).unwrap();
    assert_eq!(kept.chars().count(), MAX_FILE_NAME);
    assert_eq!(kept, "é".repeat(200));
    assert_eq!(MAX_FILE_NAME, 200);
    assert_eq!(hex(&[0, 15, 16, 255]), "000f10ff");
    assert_eq!(Body::Text("ab").bytes(), b"ab");
    assert_eq!(Body::Bytes(b"cd").bytes(), b"cd");
    assert_eq!(
        [UPLOAD, PENDING_EXTRACTION],
        ["upload", "pending_extraction"]
    );
    assert_eq!(InboxStatus::PendingExtraction.as_str(), PENDING_EXTRACTION);
}

#[derive(Clone)]
struct Probe {
    source: &'static str,
    raw: Option<&'static str>,
    file: Option<&'static [u8]>,
    content_type: Option<&'static str>,
    file_name: Option<String>,
    status: &'static str,
    error_code: Option<&'static str>,
}

fn uploaded() -> Probe {
    Probe {
        source: UPLOAD,
        raw: None,
        file: Some(PDF),
        content_type: Some("application/pdf"),
        file_name: Some("scan.pdf".into()),
        status: PENDING_EXTRACTION,
        error_code: None,
    }
}

async fn probe(db: &Db, tenant: TenantId, probe: Probe) -> Option<String> {
    let sql = "INSERT INTO inbox_documents (tenant_id, source, external_id, raw, file, \
               content_type, file_name, raw_sha256, status, error_code) \
               VALUES ($1, $2, gen_random_uuid()::text, $3, $4, $5, $6, $7, $8, $9)";
    let inserted = sqlx::query(sql)
        .bind(tenant.as_uuid())
        .bind(probe.source)
        .bind(probe.raw)
        .bind(probe.file)
        .bind(probe.content_type)
        .bind(probe.file_name)
        .bind(sha256(""))
        .bind(probe.status)
        .bind(probe.error_code)
        .execute(db.pool())
        .await;
    inserted.err().map(|error| {
        let constraint = error.as_database_error().and_then(|db| db.constraint());
        constraint.map_or_else(|| error.to_string(), str::to_string)
    })
}

type Change = fn(&mut Probe);

const CHECKS: [(Change, Option<&str>); 18] = [
    (|_| {}, None),
    (|p| p.content_type = Some("application/xml"), None),
    (|p| p.content_type = Some("image/png"), None),
    (|p| p.content_type = Some("image/jpeg"), None),
    (|p| p.file_name = Some("a".repeat(200)), None),
    (
        |p| (p.status, p.error_code) = (INVALID, Some(XML_INVALID.as_str())),
        None,
    ),
    (
        |p| (p.source, p.raw, p.file) = (PEPPOL, Some("<a/>"), None),
        None,
    ),
    (|p| p.raw = Some("<a/>"), Some("body")),
    (|p| p.file = None, Some("body")),
    (|p| p.content_type = None, Some("upload")),
    (|p| p.file_name = None, Some("upload")),
    (|p| p.content_type = Some("image/gif"), Some("content_type")),
    (|p| p.file_name = Some("a".repeat(201)), Some("file_name")),
    (|p| p.file_name = Some(String::new()), Some("file_name")),
    (|p| p.source = "email", Some("source")),
    (|p| p.status = "booked", Some("status")),
    (|p| p.error_code = Some(XML_INVALID.as_str()), Some("error")),
    (|p| p.status = INVALID, Some("error")),
];

#[tokio::test]
async fn r1_upload_rows_obey_the_new_checks() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let alpha = organization(db, "alpha", "12345678").await;
    for (index, (change, expected)) in CHECKS.into_iter().enumerate() {
        let mut row = uploaded();
        change(&mut row);
        let refused = probe(db, alpha, row).await;
        let expected = expected.map(|name| format!("inbox_documents_{name}_check"));
        assert_eq!(refused, expected, "case {index}");
    }
    test_db.drop_db().await.unwrap();
}
