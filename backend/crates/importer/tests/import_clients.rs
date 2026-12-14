#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::get_document;
use importer::{
    Action, CommitImport, ImportBatch, ImportError, ImportReport, ImportResult, ImportSource,
    MatchField, RecordKind, dry_run, list_runs,
};
use kernel::codes::{INVALID_QUANTITY, INVALID_VAT_NUMBER};
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, TenantId, UserId};
use serde_json::{Value, json};
use sqlx::types::Uuid;

struct World {
    test_db: TestDb,
    org: TenantId,
    other: TenantId,
    user: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
        let org = sqlx::query_scalar(sql)
            .bind("alpha")
            .fetch_one(pool)
            .await
            .unwrap();
        let other = sqlx::query_scalar(sql)
            .bind("beta")
            .fetch_one(pool)
            .await
            .unwrap();
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@x.test', 'U') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        World {
            org: TenantId::from_uuid(org),
            other: TenantId::from_uuid(other),
            user: UserId::from_uuid(user),
            test_db,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn run_in<C: Command>(&self, org: TenantId, role: R, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, org, role, cmd).await
    }

    async fn commit_in(&self, org: TenantId, batch: &ImportBatch) -> AppResult<ImportResult> {
        let source = ImportSource::Manual;
        let cmd = CommitImport {
            source,
            batch: batch.clone(),
        };
        self.run_in(org, R::Owner, cmd).await
    }

    async fn commit(&self, batch: &ImportBatch) -> AppResult<ImportResult> {
        self.commit_in(self.org, batch).await
    }

    async fn dry(&self, org: TenantId, batch: &ImportBatch) -> ImportReport {
        dry_run(self.db(), org, ImportSource::Manual, batch)
            .await
            .unwrap()
    }

    async fn count(&self, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        let query = sqlx::query_scalar(&sql);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn counts(&self) -> [i64; 5] {
        let tables = [
            "clients",
            "documents",
            "document_lines",
            "import_refs",
            "import_runs",
        ];
        let mut found = [0; 5];
        for (slot, table) in found.iter_mut().zip(tables) {
            *slot = self.count(table).await;
        }
        found
    }

    async fn existing_client(&self, org: TenantId, vat: &str) -> Uuid {
        let sql = "INSERT INTO clients (organization_id, kind, name, vat_number) \
                   VALUES ($1, 'company', 'Existing Test BV', $2) RETURNING id";
        let query = sqlx::query_scalar(sql).bind(org.as_uuid()).bind(vat);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn audit(&self) -> Vec<(String, Value)> {
        let sql = "SELECT outcome, input::text FROM audit_log WHERE command = 'imports.commit' \
                   ORDER BY id";
        let rows: Vec<(String, String)> = sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap();
        let parse = |(outcome, input): (String, String)| (outcome, serde_json::from_str(&input));
        rows.into_iter()
            .map(|row| {
                let (outcome, input) = parse(row);
                (outcome, input.unwrap())
            })
            .collect()
    }
}

fn line(quantity: &str) -> Value {
    json!({
        "description": "Consulting",
        "quantity": quantity,
        "unit_price": "100.00",
        "vat": { "category": "S", "basis_points": 2100 },
    })
}

fn sample() -> Value {
    json!({
        "clients": [
            { "external_id": "c1", "kind": "company", "name": "Alpha Test BV",
              "email": "alpha@example.test", "address": { "city": "Teststad" },
              "payment_term_days": 14, "document_locale": "en" },
            { "external_id": "c2", "kind": "person", "name": "Bea Example" },
            { "external_id": "c3", "kind": "company", "name": "Gamma Test BV",
              "coc_number": "00000003" },
        ],
        "documents": [
            { "external_id": "d1", "kind": "invoice", "number": "F-2026-0042",
              "client_external_id": "c1", "issue_date": "2026-11-02", "due_date": "2026-11-16",
              "source_status": "paid", "lines": [line("1"), line("2")] },
            { "external_id": "d2", "kind": "invoice", "number": "F-2026-0017",
              "client_external_id": "c2", "issue_date": "2026-10-01", "locale": "nl",
              "notes": " Thanks ", "lines": [line("1")] },
            { "external_id": "d3", "kind": "quote", "number": "O-2026-0005",
              "client_external_id": "c3", "issue_date": "2026-09-01",
              "valid_until": "2026-10-01", "lines": [] },
            { "external_id": "d4", "kind": "credit_note", "number": "C-2026-0001",
              "client_external_id": "c1", "issue_date": "2026-11-20", "lines": [line("-1")] },
        ],
    })
}

fn batch(value: Value) -> ImportBatch {
    serde_json::from_value(value).unwrap()
}

fn actions(report: &ImportReport) -> (Vec<Action>, Vec<Action>) {
    let clients = report.clients.iter().map(|c| c.action).collect();
    let documents = report.documents.iter().map(|d| d.action).collect();
    (clients, documents)
}

#[tokio::test]
async fn e1_a_dry_run_reports_creates_and_writes_nothing() {
    let world = World::new().await;
    let report = world.dry(world.org, &batch(sample())).await;
    let (clients, documents) = actions(&report);
    assert_eq!(clients, [Action::Create; 3]);
    assert_eq!(documents, [Action::Create; 4]);
    assert_eq!(report.counts.clients.create, 3);
    assert_eq!(report.counts.documents.create, 4);
    assert!(report.errors.is_empty() && report.warnings.is_empty());
    assert_eq!(report.source, ImportSource::Manual);
    assert_eq!(world.counts().await, [0; 5]);
    let counters = world.count("number_counters").await;
    assert_eq!(counters, 0);
    world.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_commit_creates_imported_documents_and_a_second_commit_changes_nothing() {
    let world = World::new().await;
    let batch = batch(sample());
    let first = world.commit(&batch).await.unwrap();
    assert_eq!(world.counts().await, [3, 4, 4, 7, 1]);
    assert!(first.report.clients.iter().all(|c| c.target_id.is_some()));
    let ids: Vec<Uuid> = first
        .report
        .documents
        .iter()
        .map(|d| d.target_id.unwrap())
        .collect();
    let mut numbers = Vec::new();
    for id in &ids {
        let document = get_document(world.db(), world.org, *id).await.unwrap();
        assert_eq!(document.status, documents::DocumentStatus::Imported);
        numbers.push(document.number.unwrap());
    }
    assert_eq!(
        numbers,
        ["F-2026-0042", "F-2026-0017", "O-2026-0005", "C-2026-0001"]
    );
    let first_doc = get_document(world.db(), world.org, ids[0]).await.unwrap();
    assert_eq!(first_doc.issue_date.as_deref(), Some("2026-11-02"));
    assert_eq!(first_doc.due_date.as_deref(), Some("2026-11-16"));
    assert_eq!(first_doc.locale.as_str(), "en");
    assert_eq!(first_doc.totals.payable, "363.00");
    let buyer = first_doc.buyer.unwrap();
    assert_eq!(
        (buyer.name.as_str(), buyer.email.as_deref()),
        ("Alpha Test BV", Some("alpha@example.test"))
    );
    assert_eq!(buyer.address.city.as_deref(), Some("Teststad"));
    assert_eq!(first_doc.seller.unwrap().legal_name, "");
    let second = get_document(world.db(), world.org, ids[1]).await.unwrap();
    assert_eq!(
        (second.locale.as_str(), second.notes.as_deref()),
        ("nl", Some("Thanks"))
    );
    let quote = get_document(world.db(), world.org, ids[2]).await.unwrap();
    assert_eq!(quote.valid_until.as_deref(), Some("2026-10-01"));
    let credit = get_document(world.db(), world.org, ids[3]).await.unwrap();
    assert_eq!(
        (credit.kind, credit.totals.payable.as_str()),
        (documents::DocumentKind::CreditNote, "-121.00")
    );
    let sql = "SELECT source_status FROM documents WHERE id = $1";
    let status: Option<String> = sqlx::query_scalar(sql)
        .bind(ids[0])
        .fetch_one(world.db().pool())
        .await
        .unwrap();
    assert_eq!(status.as_deref(), Some("paid"));
    let again = world.commit(&batch).await.unwrap();
    let (clients, documents) = actions(&again.report);
    assert_eq!(clients, [Action::AlreadyImported; 3]);
    assert_eq!(documents, [Action::AlreadyImported; 4]);
    let targets: Vec<Uuid> = again
        .report
        .documents
        .iter()
        .map(|d| d.target_id.unwrap())
        .collect();
    assert_eq!(targets, ids);
    assert_eq!(world.counts().await, [3, 4, 4, 7, 2]);
    let audit = world.audit().await;
    let counts = json!({
        "clients": { "create": 3, "link": 0, "already_imported": 0, "error": 0 },
        "documents": { "create": 4, "link": 0, "already_imported": 0, "error": 0 },
        "opening_balances": { "count": 0, "total": "0.00" },
    });
    let input = json!({ "source": "manual", "clients": 3, "documents": 4 });
    let expected =
        json!({ "input": input, "output": { "run_id": first.run_id, "counts": counts } });
    assert_eq!(audit[0], ("ok".to_string(), expected));
    let runs = list_runs(world.db(), world.org).await.unwrap().runs;
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[1].id, first.run_id);
    assert_eq!(runs[0].id, again.run_id);
    assert_eq!(runs[0].summary.clients.already_imported, 3);
    assert_eq!(runs[1].summary, first.report.counts);
    assert_eq!(runs[1].source, ImportSource::Manual);
    world.test_db.drop_db().await.unwrap();
}

fn linking(vat: &str) -> ImportBatch {
    batch(json!({
        "clients": [{ "external_id": "c9", "kind": "company", "name": "Delta Test BV",
                      "vat_number": vat }],
        "documents": [],
    }))
}

#[tokio::test]
async fn e3_a_matching_vat_number_links_the_existing_client() {
    let world = World::new().await;
    let existing = world.existing_client(world.org, "NL000099998B57").await;
    let batch = linking(" nl 0000.99998.b57 ");
    let report = world.dry(world.org, &batch).await;
    let plan = &report.clients[0];
    assert_eq!(plan.action, Action::Link);
    assert_eq!(plan.target_id, Some(existing));
    assert_eq!(plan.matched_on, Some(MatchField::VatNumber));
    assert_eq!(report.counts.clients.link, 1);
    let result = world.commit(&batch).await.unwrap();
    assert_eq!(result.report.clients[0].target_id, Some(existing));
    assert_eq!(world.count("clients").await, 1);
    let sql = "SELECT target_id FROM import_refs WHERE external_id = 'c9'";
    let target: Uuid = sqlx::query_scalar(sql)
        .fetch_one(world.db().pool())
        .await
        .unwrap();
    assert_eq!(target, existing);
    let again = world.dry(world.org, &batch).await;
    assert_eq!(again.clients[0].action, Action::AlreadyImported);
    assert_eq!(again.clients[0].target_id, Some(existing));
    assert_eq!(again.clients[0].matched_on, None);
    world.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e4_errors_are_listed_and_block_the_whole_commit() {
    let world = World::new().await;
    let mut value = sample();
    value["clients"][1]["vat_number"] = json!("NL123");
    value["documents"][1]["lines"][0]["quantity"] = json!("1,5");
    let batch = batch(value);
    let report = world.dry(world.org, &batch).await;
    let expected = vec![
        ImportError::new(RecordKind::Client, "c2", "vat_number", INVALID_VAT_NUMBER),
        ImportError::new(
            RecordKind::Document,
            "d2",
            "lines[0].quantity",
            INVALID_QUANTITY,
        ),
    ];
    assert_eq!(report.errors, expected);
    let (clients, documents) = actions(&report);
    assert_eq!(clients, [Action::Create, Action::Error, Action::Create]);
    let expected = [
        Action::Create,
        Action::Error,
        Action::Create,
        Action::Create,
    ];
    assert_eq!(documents, expected);
    assert_eq!(
        report.counts.clients.error + report.counts.documents.error,
        2
    );
    let error = world.commit(&batch).await.unwrap_err();
    assert_eq!(error.code(), "import_has_errors");
    assert_eq!(error.status_code(), 409);
    assert_eq!(world.counts().await, [0; 5]);
    let audit = world.audit().await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].0, "error");
    world.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e8_only_managers_import_and_tenants_stay_apart() {
    let world = World::new().await;
    let batch = batch(sample());
    for role in [R::Bookkeeper, R::Member, R::ReadOnly] {
        let cmd = CommitImport {
            source: ImportSource::Manual,
            batch: batch.clone(),
        };
        let error = world.run_in(world.org, role, cmd).await.unwrap_err();
        assert_eq!(error.code(), "permission_denied");
    }
    assert_eq!(world.counts().await, [0; 5]);
    let cmd = CommitImport {
        source: ImportSource::Manual,
        batch: batch.clone(),
    };
    world.run_in(world.org, R::Admin, cmd).await.unwrap();
    let other = world.dry(world.other, &batch).await;
    let (clients, documents) = actions(&other);
    assert_eq!(clients, [Action::Create; 3]);
    assert_eq!(documents, [Action::Create; 4]);
    world.existing_client(world.org, "NL000099998B57").await;
    let report = world.dry(world.other, &linking("NL000099998B57")).await;
    assert_eq!(report.clients[0].action, Action::Create);
    world.commit_in(world.other, &batch).await.unwrap();
    assert!(list_runs(world.db(), world.other).await.unwrap().runs.len() == 1);
    let rompslomp = dry_run(world.db(), world.org, ImportSource::Rompslomp, &batch);
    let report = rompslomp.await.unwrap();
    assert_eq!(report.clients[0].action, Action::Link);
    assert_eq!(report.documents[0].action, Action::Error);
    world.test_db.drop_db().await.unwrap();
}
