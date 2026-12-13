#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{AddLine, CreateDocument, Document, HeaderInput, LineInput, LineVat, UpdateHeader};
use importer::documents::INVALID_NUMBER;
use importer::{
    Action, CommitImport, CounterRaise, ImportBatch, ImportError, ImportReport, ImportResult,
    ImportSource, ImportWarning, RecordKind, dry_run,
};
use invoicing::IssueInvoice;
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, TenantId, UserId};
use numbering::{Kind, UpdateSeries};
use org::{ProfileAddressInput, ProfileInput, UpdateProfile, get_profile};
use serde_json::{Value, json};
use sqlx::types::Uuid;

fn numeric(text: &str) -> String {
    let digit = |c: char| match c {
        '0'..='9' => c.to_string(),
        _ => (u32::from(c) - u32::from('A') + 10).to_string(),
    };
    text.chars().map(digit).collect()
}

fn mod97(digits: &str) -> u64 {
    let mut rest = String::new();
    for chunk in digits.as_bytes().chunks(7) {
        rest.push_str(std::str::from_utf8(chunk).unwrap());
        rest = (rest.parse::<u64>().unwrap() % 97).to_string();
    }
    rest.parse().unwrap()
}

fn iban(country: &str, bban: &str) -> String {
    let check = 98 - mod97(&numeric(&format!("{bban}{country}00")));
    format!("{country}{check:02}{bban}")
}

fn s(value: &str) -> Option<String> {
    Some(value.to_string())
}

fn profile() -> ProfileInput {
    ProfileInput {
        legal_name: s("Seller Test BV"),
        address: ProfileAddressInput {
            street: s("Teststraat 1"),
            postal_code: s("1234 AB"),
            city: s("Teststad"),
            country_code: s("NL"),
        },
        vat_number: s("NL123456789B01"),
        coc_number: s("12345678"),
        iban: Some(iban("NL", "ZZZZ0000000001")),
        bic: s("ZZZZNL2A"),
        email: s("billing@example.test"),
        phone: None,
        website: None,
    }
}

struct World {
    test_db: TestDb,
    org: TenantId,
    user: UserId,
    client: Uuid,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('alpha', 'alpha') RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@x.test', 'U') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name, street, postal_code, city) \
                   VALUES ($1, 'company', 'Buyer Test BV', 'Klantweg 2', '5678 CD', 'Klantdorp') \
                   RETURNING id";
        let client = sqlx::query_scalar(sql)
            .bind(org)
            .fetch_one(pool)
            .await
            .unwrap();
        let world = World {
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
            client,
            test_db,
        };
        let version = get_profile(world.db(), world.org).await.unwrap().version;
        let update = UpdateProfile {
            expected_version: version,
            profile: profile(),
        };
        world.run(update).await.unwrap();
        let sql = "INSERT INTO import_refs (organization_id, source, record_kind, external_id, \
                   target_id) VALUES ($1, 'manual', 'client', 'known', $2)";
        let query = sqlx::query(sql).bind(org).bind(client);
        query.execute(world.db().pool()).await.unwrap();
        world
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, self.org, R::Owner, cmd).await
    }

    async fn commit(&self, batch: &ImportBatch) -> AppResult<ImportResult> {
        let source = ImportSource::Manual;
        let batch = batch.clone();
        self.run(CommitImport { source, batch }).await
    }

    async fn dry(&self, batch: &ImportBatch) -> ImportReport {
        dry_run(self.db(), self.org, ImportSource::Manual, batch)
            .await
            .unwrap()
    }

    async fn counters(&self) -> Vec<(String, String, i32)> {
        let sql = "SELECT kind, period, last_value FROM number_counters ORDER BY kind, period";
        sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap()
    }

    async fn draft(&self) -> Document {
        let header = header(self.client);
        let create = CreateDocument {
            kind: "invoice".into(),
            header,
        };
        let document = self.run(create).await.unwrap();
        let add = AddLine {
            id: document.id,
            expected_version: document.version,
            line: line_input(),
            position: None,
        };
        self.run(add).await.unwrap()
    }

    async fn issue(&self, document: &Document, date: &str) -> AppResult<Document> {
        let issue = IssueInvoice {
            id: document.id,
            expected_version: document.version,
            issue_date: s(date),
        };
        self.run(issue).await
    }
}

fn header(client_id: Uuid) -> HeaderInput {
    HeaderInput {
        client_id,
        locale: None,
        discount_basis_points: None,
        notes: None,
        buyer_reference: None,
    }
}

fn line_input() -> LineInput {
    LineInput {
        description: "Work".into(),
        quantity: "1".into(),
        unit: "piece".into(),
        unit_price: "100.00".into(),
        vat: LineVat {
            category: "S".into(),
            basis_points: 2100,
        },
        kind: None,
        optional: None,
        tiers: None,
    }
}

fn document(id: &str, kind: &str, number: &str, date: &str) -> Value {
    json!({
        "external_id": id, "kind": kind, "number": number, "client_external_id": "known",
        "issue_date": date,
        "lines": [{ "description": "Work", "quantity": "1", "unit_price": "100.00",
                    "vat": { "category": "S", "basis_points": 2100 } }],
    })
}

fn batch(documents: Vec<Value>) -> ImportBatch {
    serde_json::from_value(json!({ "clients": [], "documents": documents })).unwrap()
}

fn errors(report: &ImportReport) -> Vec<(String, String, String)> {
    let found = report.errors.iter();
    found
        .map(|e| (e.external_id.clone(), e.field.clone(), e.code.clone()))
        .collect()
}

fn triple(id: &str, field: &str, code: &str) -> (String, String, String) {
    (id.into(), field.into(), code.into())
}

#[tokio::test]
async fn e5_numbers_that_fit_the_template_raise_the_counter() {
    let world = World::new().await;
    let fitting = batch(vec![
        document("d1", "invoice", "F-2026-0042", "2026-02-01"),
        document("d2", "invoice", "F-2026-0017", "2026-02-02"),
        document("d3", "invoice", "F-2025-0007", "2026-01-15"),
        document("q1", "quote", "O-2026-0003", "2026-02-02"),
    ]);
    let report = world.dry(&fitting).await;
    let raise = |kind, period: &str, next| CounterRaise {
        kind,
        period: period.into(),
        next,
    };
    let expected = vec![
        raise(Kind::Invoice, "2025", 8),
        raise(Kind::Invoice, "2026", 43),
        raise(Kind::Quote, "2026", 4),
    ];
    assert_eq!(report.counters, expected);
    assert!(world.counters().await.is_empty());
    world.commit(&fitting).await.unwrap();
    let issued = world
        .issue(&world.draft().await, "2026-03-02")
        .await
        .unwrap();
    assert_eq!(issued.number.as_deref(), Some("F-2026-0043"));
    let counters = world.counters().await;
    let expected = vec![
        ("invoice".to_string(), "2025".to_string(), 7),
        ("invoice".to_string(), "2026".to_string(), 43),
        ("quote".to_string(), "2026".to_string(), 3),
    ];
    assert_eq!(counters, expected);
    let lower = batch(vec![document("d4", "invoice", "F-2026-0010", "2026-02-03")]);
    assert!(world.dry(&lower).await.counters.is_empty());
    world.commit(&lower).await.unwrap();
    let outside = batch(vec![document("d5", "invoice", "2025-118", "2025-06-01")]);
    let report = world.dry(&outside).await;
    assert_eq!(report.documents[0].action, Action::Create);
    assert!(report.counters.is_empty());
    world.commit(&outside).await.unwrap();
    assert_eq!(world.counters().await, expected);
    world.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e5_the_current_template_and_reset_decide_the_period() {
    let world = World::new().await;
    let update = UpdateSeries {
        kind: Kind::Invoice,
        expected_version: 0,
        template: "INV{YY}{MM}-{SEQ:3}".into(),
        reset: "monthly".into(),
    };
    world.run(update).await.unwrap();
    let docs = batch(vec![
        document("d1", "invoice", "INV2603-012", "2026-03-05"),
        document("d2", "invoice", "F-2026-0042", "2026-03-05"),
        document("d3", "credit_note", "C-2026-0002", "2026-03-05"),
    ]);
    let report = world.dry(&docs).await;
    let expected = vec![
        CounterRaise {
            kind: Kind::CreditNote,
            period: "2026".into(),
            next: 3,
        },
        CounterRaise {
            kind: Kind::Invoice,
            period: "2026-03".into(),
            next: 13,
        },
    ];
    assert_eq!(report.counters, expected);
    world.commit(&docs).await.unwrap();
    let issued = world
        .issue(&world.draft().await, "2026-03-06")
        .await
        .unwrap();
    assert_eq!(issued.number.as_deref(), Some("INV2603-013"));
    world.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e5_taken_and_duplicate_numbers_are_errors() {
    let world = World::new().await;
    let issued = world
        .issue(&world.draft().await, "2026-03-02")
        .await
        .unwrap();
    assert_eq!(issued.number.as_deref(), Some("F-2026-0001"));
    let first = batch(vec![document("x1", "invoice", "X-1", "2026-01-05")]);
    world.commit(&first).await.unwrap();
    let docs = batch(vec![
        document("d1", "invoice", "F-2026-0001", "2026-01-05"),
        document("d2", "invoice", "A-7", "2026-01-05"),
        document("d3", "invoice", "A-7", "2026-01-06"),
        document("d4", "quote", "A-7", "2026-01-06"),
        document("d5", "credit_note", "F-2026-0001", "2026-01-06"),
        document("x1", "invoice", "X-1", "2026-01-05"),
        document("x2", "invoice", "X-1", "2026-01-05"),
    ]);
    let report = world.dry(&docs).await;
    let expected = vec![
        triple("d1", "number", "number_taken"),
        triple("d2", "number", "duplicate_number"),
        triple("d3", "number", "duplicate_number"),
        triple("d5", "number", "number_taken"),
        triple("x2", "number", "number_taken"),
    ];
    assert_eq!(errors(&report), expected);
    let actions: Vec<Action> = report.documents.iter().map(|d| d.action).collect();
    let (c, e, a) = (Action::Create, Action::Error, Action::AlreadyImported);
    assert_eq!(actions, [e, e, e, c, e, a, e]);
    assert_eq!(
        world.commit(&docs).await.unwrap_err().code(),
        "import_has_errors"
    );
    world.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e6_imported_documents_are_read_only_and_count_for_chronology() {
    let world = World::new().await;
    let docs = batch(vec![document("d1", "invoice", "H-1", "2026-11-30")]);
    let result = world.commit(&docs).await.unwrap();
    let id = result.report.documents[0].target_id.unwrap();
    let imported = documents::get_document(world.db(), world.org, id)
        .await
        .unwrap();
    let add = AddLine {
        id,
        expected_version: imported.version,
        line: line_input(),
        position: None,
    };
    assert_eq!(world.run(add).await.unwrap_err().code(), "not_editable");
    let update = UpdateHeader {
        id,
        expected_version: imported.version,
        header: header(world.client),
    };
    assert_eq!(world.run(update).await.unwrap_err().code(), "not_editable");
    let error = world.issue(&imported, "2026-11-30").await.unwrap_err();
    assert_eq!(error.code(), "not_editable");
    let early = world
        .issue(&world.draft().await, "2026-03-02")
        .await
        .unwrap_err();
    assert_eq!(early.code(), "date_before_last_issued");
    world.test_db.drop_db().await.unwrap();
}

fn with_totals(payable: &str) -> Value {
    let mut value = document("d1", "invoice", "T-1", "2026-02-01");
    value["source_totals"] = json!({ "tax_exclusive": "100", "vat_total": "21.00",
                                     "payable": payable });
    value
}

#[tokio::test]
async fn e7_differing_source_totals_warn_without_blocking() {
    let world = World::new().await;
    let docs = batch(vec![with_totals("121.01")]);
    let report = world.dry(&docs).await;
    let expected = vec![ImportWarning {
        code: "totals_mismatch".into(),
        external_id: "d1".into(),
        field: "payable".into(),
        ours: "121.00".into(),
        theirs: "121.01".into(),
    }];
    assert_eq!(report.warnings, expected);
    assert!(
        world
            .dry(&batch(vec![with_totals("121.00")]))
            .await
            .warnings
            .is_empty()
    );
    let result = world.commit(&docs).await.unwrap();
    assert_eq!(result.report.warnings, expected);
    assert_eq!(result.report.documents[0].action, Action::Create);
    world.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn documents_are_checked_field_by_field() {
    let world = World::new().await;
    let mut bad = document("d1", "invoice", &"N".repeat(41), "2026-02-30");
    bad["due_date"] = json!("2026-13-01");
    bad["valid_until"] = json!("someday");
    bad["client_external_id"] = json!("nobody");
    bad["source_status"] = json!("s".repeat(41));
    bad["locale"] = json!("fr");
    bad["lines"][0]["unit"] = json!("bucket");
    let mut fine = document("d2", "quote", &"N".repeat(40), "2026-02-28");
    fine["source_status"] = json!("s".repeat(40));
    fine["valid_until"] = json!("2026-03-30");
    let empty = document("d3", "invoice", "", "2026-02-01");
    let report = world.dry(&batch(vec![bad, fine, empty])).await;
    let expected = vec![
        triple("d1", "number", "invalid_number"),
        triple("d1", "issue_date", "invalid_date"),
        triple("d1", "due_date", "invalid_date"),
        triple("d1", "valid_until", "invalid_date"),
        triple("d1", "client_external_id", "unknown_client"),
        triple("d1", "source_status", "invalid_length"),
        triple("d1", "locale", "invalid_locale"),
        triple("d1", "lines[0].unit", "invalid_unit"),
        triple("d3", "number", "invalid_number"),
    ];
    assert_eq!(errors(&report), expected);
    let error = ImportError::new(RecordKind::Document, "d3", "number", INVALID_NUMBER);
    assert_eq!(report.errors.last(), Some(&error));
    let actions: Vec<Action> = report.documents.iter().map(|d| d.action).collect();
    assert_eq!(actions, [Action::Error, Action::Create, Action::Error]);
    world.test_db.drop_db().await.unwrap();
}

type Stored = (
    String,
    String,
    String,
    Option<String>,
    bool,
    Option<String>,
    String,
);

#[tokio::test]
async fn e6_an_import_finalizes_its_documents_and_locks_their_lines() {
    let world = World::new().await;
    let mut full = with_totals("121.00");
    full["number"] = json!("F-2026-0005");
    full["due_date"] = json!("2026-03-01");
    full["source_status"] = json!("paid");
    full["locale"] = json!("en");
    full["notes"] = json!("Fictional history");
    let more = json!({ "description": "More work", "quantity": "2",
        "unit_price": "10.00", "vat": { "category": "S", "basis_points": 2100 } });
    full["lines"].as_array_mut().unwrap().push(more);
    let result = world.commit(&batch(vec![full])).await.unwrap();
    let id = result.report.documents[0].target_id.unwrap();
    let sql = "SELECT status, number, to_char(issue_date, 'YYYY-MM-DD'), \
               to_char(due_date, 'YYYY-MM-DD'), seller IS NOT NULL AND buyer IS NOT NULL, \
               source_status, concat_ws('/', source_tax_exclusive, source_vat_total, \
               source_payable, frozen_totals->>'tax_exclusive', frozen_totals->>'vat_total', \
               frozen_totals->>'payable', locale, notes, version) FROM documents WHERE id = $1";
    let query = sqlx::query_as(sql).bind(id);
    let stored: Stored = query.fetch_one(world.db().pool()).await.unwrap();
    let expected: Stored = (
        "imported".into(),
        "F-2026-0005".into(),
        "2026-02-01".into(),
        s("2026-03-01"),
        true,
        s("paid"),
        "100.00/21.00/121.00/120.00/25.20/145.20/en/Fictional history/1".into(),
    );
    assert_eq!(stored, expected);
    let sql = "SELECT string_agg(description || ' ' || quantity, ',' ORDER BY position) \
               FROM document_lines WHERE document_id = $1";
    let query = sqlx::query_scalar(sql).bind(id);
    let lines: String = query.fetch_one(world.db().pool()).await.unwrap();
    assert_eq!(lines, "Work 1.0000,More work 2.0000");
    let counters = vec![("invoice".to_string(), "2026".to_string(), 5)];
    assert_eq!(world.counters().await, counters);
    let mut tx = world.db().tenant_tx(world.org).await.unwrap();
    let touch = "UPDATE documents SET updated_at = now() WHERE id = $1";
    sqlx::query(touch)
        .bind(id)
        .execute(tx.conn())
        .await
        .unwrap();
    let insert = "INSERT INTO document_lines (organization_id, document_id, position, \
                  description, quantity, unit, unit_price, vat_category, vat_basis_points) \
                  SELECT organization_id, id, 3, 'Late', 1, 'piece', 1, 'S', 2100 \
                  FROM documents WHERE id = $1";
    let refused = sqlx::query(insert).bind(id).execute(tx.conn()).await;
    let error = refused.unwrap_err();
    let code = error.as_database_error().and_then(|e| e.code());
    assert_eq!(code.as_deref(), Some("P0001"));
    drop(tx);
    world.test_db.drop_db().await.unwrap();
}
