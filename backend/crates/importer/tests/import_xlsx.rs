#![cfg(test)]

use commands::execute;
use db::{Db, TestDb};
use documents::get_document;
use importer::{
    Action, CommitImport, ImportBatch, ImportError, ImportReport, ImportResult, ImportSource,
    ImportWarning, RecordKind, dry_run,
};
use kernel::codes::INVALID_AMOUNT;
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, TenantId, UserId};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use sqlx::types::Uuid;

const CHECK_VIOLATION: &str = "23514";
const RAISE_EXCEPTION: &str = "P0001";

fn copy_imported(totals: &str, number: &str) -> String {
    format!(
        "INSERT INTO documents (organization_id, kind, status, client_id, locale, number, \
         issue_date, due_date, seller, buyer, source_tax_exclusive, source_vat_total, \
         source_payable) SELECT organization_id, kind, status, client_id, locale, '{number}', \
         issue_date, due_date, seller, buyer, {totals} FROM documents WHERE id = $1 RETURNING id"
    )
}

async fn attempt(conn: &mut sqlx::PgConnection, sql: &str, id: Uuid) -> Result<(), String> {
    sqlx::query("SAVEPOINT attempt")
        .execute(&mut *conn)
        .await
        .unwrap();
    let done = sqlx::query(sql).bind(id).execute(&mut *conn).await;
    let undo = if done.is_ok() {
        "RELEASE SAVEPOINT attempt"
    } else {
        "ROLLBACK TO SAVEPOINT attempt"
    };
    sqlx::query(undo).execute(&mut *conn).await.unwrap();
    done.map(|_| ()).map_err(|error| {
        let code = error.as_database_error().and_then(|e| e.code());
        code.map(String::from).unwrap_or_default()
    })
}
const SOURCE: ImportSource = ImportSource::RompslompXlsx;

struct World {
    test_db: TestDb,
    org: TenantId,
    user: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('alpha', 'alpha') RETURNING id";
        let org = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@x.test', 'U') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        World {
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
            test_db,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn commit(&self, batch: &ImportBatch) -> AppResult<ImportResult> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        let batch = batch.clone();
        let command = CommitImport {
            source: SOURCE,
            batch,
        };
        execute(self.db(), actor, self.org, R::Owner, command).await
    }

    async fn dry(&self, batch: &ImportBatch) -> ImportReport {
        dry_run(self.db(), self.org, SOURCE, batch).await.unwrap()
    }

    async fn sql(&self, sql: &str, id: Uuid) -> Result<(), String> {
        let query = sqlx::query(sql).bind(id);
        let done = query.execute(self.db().pool()).await;
        done.map(|_| ()).map_err(|error| {
            let code = error.as_database_error().and_then(|e| e.code());
            code.map(String::from).unwrap_or_default()
        })
    }

    async fn totals(&self, id: Uuid) -> [Option<Decimal>; 3] {
        let sql = "SELECT source_tax_exclusive, source_vat_total, source_payable \
                   FROM documents WHERE id = $1";
        let row: (Option<Decimal>, Option<Decimal>, Option<Decimal>) = sqlx::query_as(sql)
            .bind(id)
            .fetch_one(self.db().pool())
            .await
            .unwrap();
        [row.0, row.1, row.2]
    }
}

fn line(description: &str, quantity: &str, price: &str) -> Value {
    json!({ "description": description, "quantity": quantity, "unit_price": price,
            "vat": { "category": "S", "basis_points": 2100 } })
}

fn document(id: &str, lines: Vec<Value>, totals: Value) -> Value {
    json!({ "external_id": id, "kind": "invoice", "number": id, "client_external_id": "k1",
            "issue_date": "2026-01-02", "lines": lines, "source_totals": totals })
}

fn batch(postal_code: &str, documents: Vec<Value>) -> ImportBatch {
    let client = json!({ "external_id": "k1", "kind": "company", "name": "Testbedrijf BV",
                         "address": { "postal_code": postal_code, "country_code": "NL" } });
    let value = json!({ "clients": [client], "documents": documents });
    serde_json::from_value(value).unwrap()
}

fn totals(tax_exclusive: &str, vat_total: &str, payable: &str) -> Value {
    json!({ "tax_exclusive": tax_exclusive, "vat_total": vat_total, "payable": payable })
}

fn dec(text: &str) -> Option<Decimal> {
    Some(text.parse().unwrap())
}

#[tokio::test]
async fn e5_an_invalid_postal_code_is_dropped_with_a_warning() {
    let world = World::new().await;
    let docs = vec![document(
        "2026010001",
        vec![line("Werk", "1", "10.00")],
        Value::Null,
    )];
    let input = batch("9723", docs);
    let report = world.dry(&input).await;
    assert_eq!(report.clients[0].action, Action::Create);
    assert_eq!(report.documents[0].action, Action::Create);
    let warning = ImportWarning {
        code: "dropped_invalid".into(),
        external_id: "k1".into(),
        field: "address.postal_code".into(),
        ours: String::new(),
        theirs: "9723".into(),
    };
    assert_eq!(report.warnings, vec![warning.clone()]);
    assert!(report.errors.is_empty());
    let result = world.commit(&input).await.unwrap();
    assert_eq!(result.report.warnings, vec![warning]);
    let id = result.report.clients[0].target_id.unwrap();
    let sql = "SELECT postal_code, country_code FROM clients WHERE id = $1";
    let stored: (Option<String>, String) = sqlx::query_as(sql)
        .bind(id)
        .fetch_one(world.db().pool())
        .await
        .unwrap();
    assert_eq!(stored, (None, "NL".into()));
    let document = result.report.documents[0].target_id.unwrap();
    let view = get_document(world.db(), world.org, document).await.unwrap();
    assert_eq!(
        (view.status, view.client_id),
        (documents::DocumentStatus::Imported, id)
    );
    let sql = "SELECT source FROM import_refs ORDER BY record_kind";
    let sources: Vec<String> = sqlx::query_scalar(sql)
        .fetch_all(world.db().pool())
        .await
        .unwrap();
    assert_eq!(sources, ["rompslomp_xlsx", "rompslomp_xlsx"]);
    let valid = world.dry(&batch("9723 AB", Vec::new())).await;
    assert!(valid.warnings.is_empty());
    world.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5_imported_lines_may_have_empty_descriptions() {
    let world = World::new().await;
    let lines = vec![line("", "1.0", "0.01"), line("Werk", "2", "5.00")];
    let input = batch("1234 AB", vec![document("2026010002", lines, Value::Null)]);
    let report = world.dry(&input).await;
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let result = world.commit(&input).await.unwrap();
    let id = result.report.documents[0].target_id.unwrap();
    let view = get_document(world.db(), world.org, id).await.unwrap();
    let descriptions: Vec<&str> = view.lines.iter().map(|l| l.description.as_str()).collect();
    assert_eq!(descriptions, ["", "Werk"]);
    assert_eq!(view.source_totals, None);
    assert_eq!(world.totals(id).await, [None, None, None]);
    world.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e6_source_totals_are_stored_next_to_the_engine_totals() {
    let world = World::new().await;
    let lines = vec![line("Werk", "2", "3000.00")];
    let source = totals("3000.00", "630.00", "3630.00");
    let input = batch("1234 AB", vec![document("2026010003", lines, source)]);
    let report = world.dry(&input).await;
    let fields: Vec<(&str, &str, &str)> = report
        .warnings
        .iter()
        .map(|w| (w.field.as_str(), w.ours.as_str(), w.theirs.as_str()))
        .collect();
    let expected = [
        ("tax_exclusive", "6000.00", "3000.00"),
        ("vat_total", "1260.00", "630.00"),
        ("payable", "7260.00", "3630.00"),
    ];
    assert_eq!(fields, expected);
    assert!(report.warnings.iter().all(|w| w.code == "totals_mismatch"));
    let result = world.commit(&input).await.unwrap();
    let id = result.report.documents[0].target_id.unwrap();
    assert_eq!(
        world.totals(id).await,
        [dec("3000.00"), dec("630.00"), dec("3630.00")]
    );
    let view = get_document(world.db(), world.org, id).await.unwrap();
    let stored = view.source_totals.unwrap();
    let stored = [stored.tax_exclusive, stored.vat_total, stored.payable];
    assert_eq!(stored, ["3000.00", "630.00", "3630.00"]);
    assert_eq!(view.totals.tax_exclusive, "6000.00");
    assert_eq!(view.totals.payable, "7260.00");
    world.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5_unusable_source_totals_are_errors() {
    let world = World::new().await;
    let lines = vec![line("Werk", "1", "10.00")];
    let source = totals("x", "2.10", "1000000000000");
    let input = batch("1234 AB", vec![document("2026010004", lines, source)]);
    let report = world.dry(&input).await;
    let error =
        |field: &str| ImportError::new(RecordKind::Document, "2026010004", field, INVALID_AMOUNT);
    let expected = vec![
        error("source_totals.tax_exclusive"),
        error("source_totals.payable"),
    ];
    assert_eq!(report.errors, expected);
    assert_eq!(report.documents[0].action, Action::Error);
    assert!(report.warnings.is_empty());
    let refused = world.commit(&input).await.unwrap_err();
    assert_eq!(refused.code(), "import_has_errors");
    world.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r1_the_database_guards_descriptions_and_source_totals() {
    let world = World::new().await;
    let lines = vec![line("Werk", "1", "10.00")];
    let source = totals("10.00", "2.10", "12.10");
    let input = batch("1234 AB", vec![document("2026010005", lines, source)]);
    let result = world.commit(&input).await.unwrap();
    let imported = result.report.documents[0].target_id.unwrap();
    let client = result.report.clients[0].target_id.unwrap();
    let sql = "INSERT INTO documents (organization_id, kind, client_id, locale) \
               SELECT organization_id, 'invoice', id, 'nl' FROM clients WHERE id = $1 RETURNING id";
    let draft: Uuid = sqlx::query_scalar(sql)
        .bind(client)
        .fetch_one(world.db().pool())
        .await
        .unwrap();
    let insert = |description: &str, position: i32| {
        format!(
            "INSERT INTO document_lines (organization_id, document_id, position, description, \
             quantity, unit, unit_price, vat_category, vat_basis_points) \
             SELECT organization_id, id, {position}, '{description}', 1, 'piece', 1, 'S', 2100 \
             FROM documents WHERE id = $1"
        )
    };
    let violation = Err(CHECK_VIOLATION.to_string());
    assert_eq!(world.sql(&insert("", 1), draft).await, violation);
    assert_eq!(world.sql(&insert("Werk", 1), draft).await, Ok(()));
    let blank = "UPDATE document_lines SET description = '' WHERE document_id = $1";
    assert_eq!(world.sql(blank, draft).await, violation);
    let long = "x".repeat(2001);
    let immutable = Err(RAISE_EXCEPTION.to_string());
    assert_eq!(world.sql(&insert(&long, 2), imported).await, immutable);
    assert_eq!(world.sql(&insert("", 2), imported).await, immutable);
    assert_eq!(world.sql(blank, imported).await, immutable);
    let partial = "UPDATE documents SET source_payable = NULL WHERE id = $1";
    assert_eq!(world.sql(partial, imported).await, immutable);
    let cleared = "UPDATE documents SET source_tax_exclusive = NULL, source_vat_total = NULL, \
                   source_payable = NULL WHERE id = $1";
    assert_eq!(world.sql(cleared, imported).await, immutable);
    let mut tx = world.db().pool().begin().await.unwrap();
    let fresh: Uuid = sqlx::query_scalar(&copy_imported("10.00, 2.10, 12.10", "2026010098"))
        .bind(imported)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(attempt(&mut tx, &insert("", 1), fresh).await, immutable);
    assert_eq!(attempt(&mut tx, &insert(&long, 2), fresh).await, immutable);
    let partial = copy_imported("NULL, NULL, 12.10", "2026010099");
    assert_eq!(attempt(&mut tx, &partial, imported).await, violation);
    tx.rollback().await.unwrap();
    let refs = "INSERT INTO import_refs (organization_id, source, record_kind, external_id, \
                target_id) SELECT organization_id, 'other', 'client', 'k2', id FROM clients \
                WHERE id = $1";
    assert_eq!(world.sql(refs, client).await, violation);
    world.test_db.drop_db().await.unwrap();
}
