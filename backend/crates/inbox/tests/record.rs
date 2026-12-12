#![cfg(test)]

use commands::{Batch, execute};
use db::{Db, TestDb};
use inbox::checks::{IBAN, LINE_SUM};
use inbox::record::{AI_SOURCE, EXTRACTION_ORIGIN, NOT_PENDING, RECORD_COMMAND};
use inbox::store::PEPPOL;
use inbox::{
    Arrival, DocumentFields, InboxDocument, NewInboxDocument, ReadLine, RecordInboxFields,
    UploadInboxDocument, read_document, receive,
};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole, TenantId, UserId};
use serde_json::{Value, json};
use uuid::Uuid;

const INVOICE_XML: &str = include_str!("fixtures/supplier-invoice.xml");
const PDF: &[u8] = include_bytes!("fixtures/tiny.pdf");
const PNG: &[u8] = include_bytes!("fixtures/tiny.png");

struct World {
    test_db: TestDb,
    tenant: TenantId,
    user: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let tenant = organization(test_db.db(), "alpha").await;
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

    fn actor(&self) -> Actor {
        Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        }
    }

    async fn upload_to(&self, tenant: TenantId, name: &str, bytes: &[u8]) -> Uuid {
        let command = UploadInboxDocument::new(Some(name.into()), bytes.to_vec());
        let role = MembershipRole::Member;
        let stored = execute(self.db(), self.actor(), tenant, role, command).await;
        stored.unwrap().id
    }

    async fn pending(&self) -> Uuid {
        self.upload_to(self.tenant, "scan.pdf", PDF).await
    }

    async fn record_as(
        &self,
        tenant: TenantId,
        role: MembershipRole,
        inbox_id: Uuid,
        fields: DocumentFields,
    ) -> AppResult<InboxDocument> {
        let command = RecordInboxFields { inbox_id, fields };
        execute(self.db(), self.actor(), tenant, role, command).await
    }

    async fn record(&self, inbox_id: Uuid, fields: DocumentFields) -> AppResult<InboxDocument> {
        let role = MembershipRole::Member;
        self.record_as(self.tenant, role, inbox_id, fields).await
    }

    async fn stamp(&self, id: Uuid) -> (Option<String>, Option<Uuid>, bool) {
        let sql = "SELECT fields_source, fields_by, fields_at IS NOT NULL \
                   AND fields_at > now() - interval '1 minute' FROM inbox_documents WHERE id = $1";
        let found = sqlx::query_as(sql).bind(id);
        found.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn audits(&self) -> Vec<(String, String, Option<String>, Value)> {
        let sql = "SELECT command, outcome, error_code, input FROM audit_log \
                   WHERE command = $1 ORDER BY id";
        let found = sqlx::query_as(sql).bind(RECORD_COMMAND);
        found.fetch_all(self.db().pool()).await.unwrap()
    }

    async fn events(&self) -> Vec<(String, Value, bool)> {
        let sql = "SELECT topic, payload, audit_id IS NOT NULL FROM outbox_events \
                   WHERE topic = 'inbox.fields_recorded' ORDER BY id";
        let found = sqlx::query_as(sql);
        found.fetch_all(self.db().pool()).await.unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

async fn organization(db: &Db, slug: &str) -> TenantId {
    let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
    let id: Uuid = sqlx::query_scalar(sql)
        .bind(slug)
        .fetch_one(db.pool())
        .await
        .unwrap();
    TenantId::from_uuid(id)
}

fn line(description: &str, quantity: &str, cents: i64) -> ReadLine {
    ReadLine {
        description: description.into(),
        quantity: quantity.into(),
        line_extension_cents: cents,
    }
}

fn fields() -> DocumentFields {
    DocumentFields {
        kind: "invoice".into(),
        number: "SUP-2026-0201".into(),
        issue_date: "2026-05-04".into(),
        due_date: Some("2026-06-03".into()),
        currency: "EUR".into(),
        supplier_name: "Fictional Paper BV".into(),
        supplier_vat: Some("BE0123456749".into()),
        supplier_coc: Some("0123456749".into()),
        payee_iban: Some("DE89370400440532013000".into()),
        lines: vec![
            line("Fictional paper", "3", 9000),
            line("Fictional ink", "0.5", 1000),
        ],
        line_extension_cents: 10000,
        tax_exclusive_cents: 10000,
        tax_cents: 2100,
        tax_inclusive_cents: 12100,
        payable_cents: 12100,
    }
}

#[tokio::test]
async fn r3_r5_the_happy_path_makes_the_document_received_by_hand() {
    let w = World::new().await;
    let id = w.pending().await;
    assert_eq!(w.stamp(id).await, (None, None, false));
    let recorded = w.record(id, fields()).await.unwrap();
    assert_eq!(recorded.id, id);
    assert_eq!(recorded.status, "received");
    assert_eq!(recorded.fields_source.as_deref(), Some("manual"));
    assert_eq!(recorded.check_failures, Vec::<String>::new());
    assert_eq!(recorded.error_code, None);
    assert_eq!(recorded.kind.as_deref(), Some("invoice"));
    assert_eq!(recorded.number.as_deref(), Some("SUP-2026-0201"));
    assert_eq!(recorded.issue_date.as_deref(), Some("2026-05-04"));
    assert_eq!(recorded.due_date.as_deref(), Some("2026-06-03"));
    assert_eq!(recorded.currency.as_deref(), Some("EUR"));
    assert_eq!(
        recorded.supplier_name.as_deref(),
        Some("Fictional Paper BV")
    );
    assert_eq!(recorded.supplier_vat.as_deref(), Some("BE0123456749"));
    assert_eq!(recorded.supplier_coc.as_deref(), Some("0123456749"));
    assert_eq!(
        recorded.payee_iban.as_deref(),
        Some("DE89370400440532013000")
    );
    assert_eq!(
        (recorded.sender_scheme, recorded.sender_value),
        (None, None)
    );
    let amounts = [
        recorded.tax_exclusive_cents,
        recorded.tax_cents,
        recorded.tax_inclusive_cents,
        recorded.payable_cents,
    ];
    assert_eq!(amounts, [Some(10000), Some(2100), Some(12100), Some(12100)]);
    assert_eq!(recorded.lines, fields().lines);
    assert_eq!(recorded.content_type.as_deref(), Some("application/pdf"));
    let expected = (Some("manual".to_string()), Some(w.user.as_uuid()), true);
    assert_eq!(w.stamp(id).await, expected);
    let events = w.events().await;
    let event = (
        "inbox.fields_recorded".to_string(),
        json!({ "inbox_id": id }),
        true,
    );
    assert_eq!(events, [event]);
    w.drop().await;
}

#[tokio::test]
async fn r3_r5_soft_failures_are_stored_and_do_not_block() {
    let w = World::new().await;
    let id = w.pending().await;
    let soft = DocumentFields {
        line_extension_cents: 10001,
        payee_iban: Some("DE89370400440532013001".into()),
        ..fields()
    };
    let recorded = w.record(id, soft).await.unwrap();
    assert_eq!(recorded.status, "received");
    assert_eq!(recorded.check_failures, [LINE_SUM.as_str(), IBAN.as_str()]);
    assert_eq!(recorded.fields_source.as_deref(), Some("manual"));
    w.drop().await;
}

#[tokio::test]
async fn r3_e1_a_credit_note_keeps_positive_amounts() {
    let w = World::new().await;
    let id = w.upload_to(w.tenant, "credit.png", PNG).await;
    let credit = DocumentFields {
        kind: "credit_note".into(),
        ..fields()
    };
    let recorded = w.record(id, credit).await.unwrap();
    assert_eq!(recorded.kind.as_deref(), Some("credit_note"));
    assert_eq!(recorded.payable_cents, Some(12100));
    assert_eq!(recorded.check_failures, Vec::<String>::new());
    let negative = DocumentFields {
        kind: "credit_note".into(),
        payable_cents: -12100,
        ..fields()
    };
    let other = w.upload_to(w.tenant, "credit.pdf", PDF).await;
    let refused = w.record(other, negative).await.unwrap_err();
    assert_eq!(refused.status_code(), 422);
    w.drop().await;
}

#[tokio::test]
async fn r3_hard_failures_change_nothing() {
    let w = World::new().await;
    let id = w.pending().await;
    let bad = DocumentFields {
        currency: "euro".into(),
        ..fields()
    };
    let refused = w.record(id, bad).await.unwrap_err();
    assert_eq!(refused.code(), "validation_failed");
    assert_eq!(w.stamp(id).await, (None, None, false));
    assert_eq!(w.events().await, Vec::new());
    let audits = w.audits().await;
    assert_eq!(audits.len(), 1);
    assert_eq!(audits[0].1, "error");
    assert_eq!(audits[0].2.as_deref(), Some("validation_failed"));
    w.drop().await;
}

#[tokio::test]
async fn r3_e2_only_pending_documents_can_be_filled() {
    let w = World::new().await;
    let id = w.pending().await;
    w.record(id, fields()).await.unwrap();
    let again = w.record(id, fields()).await.unwrap_err();
    assert_eq!(again.status_code(), 409);
    assert_eq!(again.code(), NOT_PENDING);
    let document = read_document(INVOICE_XML).unwrap();
    let new = NewInboxDocument {
        source: PEPPOL,
        external_id: "peppol.xml",
        raw: INVOICE_XML,
        arrival: Arrival::Read {
            document: &document,
            failures: Vec::new(),
        },
    };
    let peppol = receive(w.db(), w.tenant, &new).await.unwrap().unwrap();
    assert_eq!(w.stamp(peppol).await.0.as_deref(), Some("ubl"));
    let refused = w.record(peppol, fields()).await.unwrap_err();
    assert_eq!(refused.code(), NOT_PENDING);
    let xml = w
        .upload_to(w.tenant, "broken.xml", b"<?xml version=\"1.0\"?><Invoice")
        .await;
    assert_eq!(w.stamp(xml).await.0.as_deref(), Some("ubl"));
    let refused = w.record(xml, fields()).await.unwrap_err();
    assert_eq!(refused.code(), NOT_PENDING);
    let missing = w.record(Uuid::new_v4(), fields()).await;
    assert_eq!(missing, Err(AppError::NotFound));
    assert_eq!(w.events().await.len(), 1);
    w.drop().await;
}

#[tokio::test]
async fn r3_tenants_and_roles_are_kept_apart() {
    let w = World::new().await;
    let beta = organization(w.db(), "beta").await;
    let theirs = w.upload_to(beta, "scan.pdf", PDF).await;
    let member = MembershipRole::Member;
    let foreign = w.record_as(w.tenant, member, theirs, fields()).await;
    assert_eq!(foreign, Err(AppError::NotFound));
    assert_eq!(w.stamp(theirs).await, (None, None, false));
    let id = w.pending().await;
    let reader = MembershipRole::ReadOnly;
    let denied = w.record_as(w.tenant, reader, id, fields()).await;
    assert_eq!(denied.unwrap_err().status_code(), 403);
    assert_eq!(w.stamp(id).await, (None, None, false));
    let recorded = w.record_as(beta, member, theirs, fields()).await.unwrap();
    assert_eq!(recorded.status, "received");
    w.drop().await;
}

#[tokio::test]
async fn r3_the_audit_holds_the_fields_but_never_the_file() {
    let w = World::new().await;
    let id = w.pending().await;
    w.record(id, fields()).await.unwrap();
    let audits = w.audits().await;
    assert_eq!(audits.len(), 1);
    let (command, outcome, code, input) = &audits[0];
    assert_eq!(
        (command.as_str(), outcome.as_str(), code),
        (RECORD_COMMAND, "ok", &None)
    );
    let expected = json!({ "inbox_id": id, "fields": serde_json::to_value(fields()).unwrap() });
    assert_eq!(input, &expected);
    let text = input.to_string();
    assert!(!text.contains("%PDF"), "{text}");
    assert!(!text.contains("scan.pdf"), "{text}");
    let sql = "SELECT count(*) FROM audit_log WHERE input::text LIKE '%PDF-%'";
    let leaked: i64 = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(leaked, 0);
    w.drop().await;
}

async fn record_with_origin(w: &World, inbox_id: Uuid, origin: Option<&str>) -> InboxDocument {
    let role = MembershipRole::Member;
    let mut batch = Batch::begin(w.db(), w.actor(), w.tenant, role)
        .await
        .unwrap();
    if let Some(origin) = origin {
        batch = batch.with_origin(origin.to_string());
    }
    let command = RecordInboxFields {
        inbox_id,
        fields: fields(),
    };
    let recorded = batch.run(command).await.unwrap();
    batch.commit().await.unwrap();
    recorded
}

#[tokio::test]
async fn r2_only_the_extraction_origin_records_ai_fields() {
    assert_eq!((EXTRACTION_ORIGIN, AI_SOURCE), ("extraction", "ai"));
    let w = World::new().await;
    let cases = [
        (Some("extraction"), "ai"),
        (None, "manual"),
        (Some("chat"), "manual"),
        (Some("api"), "manual"),
        (Some("Extraction"), "manual"),
    ];
    for (index, (origin, source)) in cases.into_iter().enumerate() {
        let bytes = [PDF, format!("\n%{index}").as_bytes()].concat();
        let id = w.upload_to(w.tenant, "scan.pdf", &bytes).await;
        let recorded = record_with_origin(&w, id, origin).await;
        assert_eq!(
            recorded.fields_source.as_deref(),
            Some(source),
            "{origin:?}"
        );
        assert_eq!(w.stamp(id).await.0.as_deref(), Some(source), "{origin:?}");
    }
    w.drop().await;
}
