#![cfg(test)]

use bank::open_items;
use commands::{Command, execute};
use db::clock::today;
use db::{Db, TestDb};
use importer::commit::{OPENING_BALANCE, OPENING_BALANCE_NOTE};
use importer::documents::{SOURCE_PAID_EXCEEDS_PAYABLE, paid_unknown};
use importer::report::OpeningBalances;
use importer::{
    Action, CommitImport, ImportBatch, ImportDocument, ImportError, ImportReport, ImportResult,
    ImportSource, ImportWarning, RecordKind, dry_run,
};
use kernel::codes::INVALID_AMOUNT;
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId, UserId};
use payments::validate::INVALID_METHOD;
use payments::{
    PaymentSummary, ReceivablesQuery, RecordPayment, VoidPayment, document_payments, receivables,
};
use reminders::prepare_due;
use rust_decimal::Decimal;
use serde_json::{Value, json};
use sqlx::types::Uuid;

const SOURCE: ImportSource = ImportSource::RompslompXlsx;

struct World {
    test_db: TestDb,
    org: TenantId,
    user: UserId,
}

type PaymentRow = (
    Decimal,
    String,
    String,
    Option<String>,
    Option<String>,
    Uuid,
);

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('alpha', 'alpha') RETURNING id";
        let org = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql =
            "INSERT INTO users (email, display_name) VALUES ('u@example.com', 'U') RETURNING id";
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

    async fn run<C: Command>(&self, command: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, self.org, R::Owner, command).await
    }

    async fn commit(&self, batch: &ImportBatch) -> ImportResult {
        let batch = batch.clone();
        let command = CommitImport {
            source: SOURCE,
            batch,
        };
        self.run(command).await.unwrap()
    }

    async fn dry(&self, batch: &ImportBatch) -> ImportReport {
        dry_run(self.db(), self.org, SOURCE, batch).await.unwrap()
    }

    async fn payments(&self) -> Vec<PaymentRow> {
        let sql = "SELECT amount, to_char(paid_on, 'YYYY-MM-DD'), method, reference, note, \
                   created_by FROM payments ORDER BY seq";
        let query = sqlx::query_as(sql);
        query.fetch_all(self.db().pool()).await.unwrap()
    }

    async fn today(&self) -> String {
        let mut tx = self.db().tenant_tx(self.org).await.unwrap();
        let found = today(tx.conn()).await.unwrap();
        tx.rollback().await.unwrap();
        found.to_string()
    }

    async fn summary(&self, id: Uuid) -> PaymentSummary {
        let found = document_payments(self.db(), self.org, id).await.unwrap();
        found.summary
    }

    async fn unsettled(&self) -> Vec<Uuid> {
        let query = ReceivablesQuery::default();
        let page = receivables(self.db(), self.org, query).await.unwrap();
        page.items.iter().map(|item| item.document_id).collect()
    }

    async fn open_items(&self) -> Vec<(Uuid, i64)> {
        let mut tx = self.db().tenant_tx(self.org).await.unwrap();
        let found = open_items(tx.conn()).await.unwrap();
        tx.rollback().await.unwrap();
        found
            .iter()
            .map(|item| (item.document_id, item.outstanding))
            .collect()
    }
}

fn document(id: &str, kind: &str, price: &str, payable: &str, extra: Value) -> Value {
    let tax_exclusive = price.to_string();
    let line = json!({ "description": "Werk", "quantity": "1", "unit_price": price,
                       "vat": { "category": "S", "basis_points": 2100 } });
    let mut value = json!({ "external_id": id, "kind": kind, "number": id,
        "client_external_id": "k1", "issue_date": "2026-01-02", "due_date": "2026-01-16",
        "lines": [line], "source_totals": { "tax_exclusive": tax_exclusive,
        "vat_total": "105.00", "payable": payable } });
    if let (Some(target), Some(fields)) = (value.as_object_mut(), extra.as_object()) {
        for (key, field) in fields {
            target.insert(key.clone(), field.clone());
        }
    }
    value
}

fn invoice(id: &str, paid: Option<&str>) -> Value {
    document(
        id,
        "invoice",
        "500.00",
        "605.00",
        json!({ "source_paid": paid }),
    )
}

fn batch(documents: Vec<Value>) -> ImportBatch {
    let client = json!({ "external_id": "k1", "kind": "company", "name": "Testbedrijf BV" });
    let value = json!({ "clients": [client], "documents": documents });
    serde_json::from_value(value).unwrap()
}

fn opening(count: usize, total: &str) -> OpeningBalances {
    OpeningBalances {
        count,
        total: total.into(),
    }
}

fn target(result: &ImportResult, index: usize) -> Uuid {
    result.report.documents[index].target_id.unwrap()
}

fn document_error(id: &str, code: kernel::Code) -> ImportError {
    ImportError::new(RecordKind::Document, id, "source_paid", code)
}

fn warning(id: &str) -> ImportWarning {
    ImportWarning {
        code: "paid_amount_unknown".into(),
        external_id: id.into(),
        field: "source_paid".into(),
        ours: String::new(),
        theirs: "partially_paid".into(),
    }
}

#[tokio::test]
async fn e1_a_fully_paid_invoice_is_settled_by_one_opening_balance() {
    let world = World::new().await;
    let result = world
        .commit(&batch(vec![invoice("d1", Some("605.00"))]))
        .await;
    assert_eq!(result.report.counts.opening_balances, opening(1, "605.00"));
    let id = target(&result, 0);
    let today = world.today().await;
    let expected: PaymentRow = (
        Decimal::new(60_500, 2),
        today,
        "opening_balance".into(),
        None,
        Some("Opening balance from import".into()),
        world.user.as_uuid(),
    );
    assert_eq!(world.payments().await, vec![expected]);
    assert_eq!(
        (OPENING_BALANCE, OPENING_BALANCE_NOTE),
        ("opening_balance", "Opening balance from import")
    );
    let summary = world.summary(id).await;
    assert_eq!(
        (summary.status.as_str(), summary.outstanding.as_str()),
        ("settled", "0.00")
    );
    assert_eq!((summary.paid.as_str(), summary.overdue), ("605.00", false));
    assert!(world.unsettled().await.is_empty());
    assert!(world.open_items().await.is_empty());
    let round = prepare_due(world.db(), world.org).await.unwrap();
    assert!(round.prepared.is_empty());
}

#[tokio::test]
async fn e2_a_partly_paid_invoice_keeps_the_rest_outstanding() {
    let world = World::new().await;
    let result = world
        .commit(&batch(vec![invoice("d1", Some("200.00"))]))
        .await;
    assert_eq!(result.report.counts.opening_balances, opening(1, "200.00"));
    let id = target(&result, 0);
    let summary = world.summary(id).await;
    let found = (summary.status.as_str(), summary.paid.as_str());
    assert_eq!(found, ("partial", "200.00"));
    assert_eq!(summary.outstanding, "405.00");
    assert_eq!(world.unsettled().await, vec![id]);
    assert_eq!(world.open_items().await, vec![(id, 40_500)]);
    assert_eq!(world.payments().await.len(), 1);
}

#[tokio::test]
async fn e3_unpaid_invoices_get_no_payment() {
    let world = World::new().await;
    let docs = vec![invoice("d1", Some("0")), invoice("d2", None)];
    let result = world.commit(&batch(docs)).await;
    assert_eq!(result.report.counts.opening_balances, opening(0, "0.00"));
    assert!(world.payments().await.is_empty());
    for index in 0..2 {
        let summary = world.summary(target(&result, index)).await;
        assert_eq!(
            (summary.status.as_str(), summary.paid.as_str()),
            ("open", "0.00")
        );
    }
    assert_eq!(world.unsettled().await.len(), 2);
    assert_eq!(world.open_items().await.len(), 2);
}

#[tokio::test]
async fn e4_reimport_records_once_and_a_void_reopens() {
    let world = World::new().await;
    let docs = batch(vec![invoice("d1", Some("605.00"))]);
    let first = world.commit(&docs).await;
    let again = world.commit(&docs).await;
    assert_eq!(again.report.documents[0].action, Action::AlreadyImported);
    assert_eq!(again.report.counts.opening_balances, opening(0, "0.00"));
    assert_eq!(world.payments().await.len(), 1);
    let id = target(&first, 0);
    let sql = "SELECT id FROM payments WHERE document_id = $1";
    let query = sqlx::query_scalar(sql).bind(id);
    let payment: Uuid = query.fetch_one(world.db().pool()).await.unwrap();
    let reason = "Booked twice".into();
    let voided = world
        .run(VoidPayment {
            id: payment,
            reason,
        })
        .await
        .unwrap();
    assert!(voided.voided);
    assert_eq!(world.summary(id).await.status, "open");
    assert_eq!(world.unsettled().await, vec![id]);
    let record = RecordPayment {
        document_id: id,
        amount: "605.00".into(),
        paid_on: world.today().await,
        method: OPENING_BALANCE.into(),
        reference: None,
        note: None,
    };
    let refused = world.run(record).await.unwrap_err();
    let AppError::Validation { fields } = refused else {
        panic!("expected AppError::Validation, got {refused:?}")
    };
    let found: Vec<(&str, &str)> = fields
        .iter()
        .map(|f| (f.field.as_str(), f.code.as_str()))
        .collect();
    assert_eq!(found, [("method", INVALID_METHOD.as_str())]);
    assert_eq!(world.payments().await.len(), 1);
}

#[tokio::test]
async fn r4_a_dry_run_counts_the_opening_balances_and_writes_nothing() {
    let world = World::new().await;
    let docs = vec![
        invoice("d1", Some("605.00")),
        invoice("d2", Some("200.5")),
        invoice("d3", Some("0")),
        invoice("d4", None),
    ];
    let report = world.dry(&batch(docs)).await;
    assert!(report.errors.is_empty());
    assert_eq!(report.counts.opening_balances, opening(2, "805.50"));
    assert!(world.payments().await.is_empty());
}

#[tokio::test]
async fn r2_paid_amounts_are_validated() {
    let world = World::new().await;
    let paid = |text: &str| json!({ "source_paid": text });
    let docs = vec![
        invoice("over", Some("605.01")),
        invoice("negative", Some("-1")),
        invoice("decimals", Some("1.001")),
        invoice("text", Some("veel")),
        document("quote", "quote", "500.00", "605.00", paid("0")),
        document("bare", "invoice", "500.00", "605.00", paid("1")),
        document("credit", "invoice", "-100.00", "-121.00", paid("0")),
        document("credit-paid", "invoice", "-100.00", "-121.00", paid("0.01")),
    ];
    let mut docs = batch(docs);
    docs.documents[5].source_totals = None;
    let report = world.dry(&docs).await;
    let expected = vec![
        document_error("over", SOURCE_PAID_EXCEEDS_PAYABLE),
        document_error("negative", INVALID_AMOUNT),
        document_error("decimals", INVALID_AMOUNT),
        document_error("text", INVALID_AMOUNT),
        document_error("quote", INVALID_AMOUNT),
        document_error("bare", INVALID_AMOUNT),
        document_error("credit-paid", SOURCE_PAID_EXCEEDS_PAYABLE),
    ];
    assert_eq!(report.errors, expected);
    assert_eq!(report.documents[6].action, Action::Create);
    assert_eq!(report.counts.opening_balances, opening(0, "0.00"));
    assert_eq!(
        SOURCE_PAID_EXCEEDS_PAYABLE.as_str(),
        "source_paid_exceeds_payable"
    );
}

#[tokio::test]
async fn r3_a_partly_paid_invoice_without_amount_is_reported() {
    let world = World::new().await;
    let partial = json!({ "source_status": "partially_paid" });
    let with_amount = json!({ "source_status": "partially_paid", "source_paid": "10.00" });
    let docs = vec![
        document("unknown", "invoice", "500.00", "605.00", partial.clone()),
        document("known", "invoice", "500.00", "605.00", with_amount),
        document("quote", "quote", "500.00", "605.00", partial.clone()),
        document("bare", "invoice", "500.00", "605.00", partial.clone()),
        document(
            "open",
            "invoice",
            "500.00",
            "605.00",
            json!({ "source_status": "unpaid" }),
        ),
    ];
    let mut docs = batch(docs);
    docs.documents[3].source_totals = None;
    let report = world.dry(&docs).await;
    assert!(report.errors.is_empty());
    assert_eq!(report.warnings, vec![warning("unknown")]);
    assert_eq!(report.counts.opening_balances, opening(1, "10.00"));
    let found: Vec<Option<ImportWarning>> = docs.documents.iter().map(paid_unknown).collect();
    assert_eq!(found, [Some(warning("unknown")), None, None, None, None]);
    world.commit(&docs).await;
    let again = world.dry(&docs).await;
    assert!(again.warnings.is_empty());
}

#[test]
fn documents_carry_the_paid_amount() {
    let value = json!({ "external_id": "d", "kind": "invoice", "number": "1",
        "client_external_id": "k", "issue_date": "2026-01-02", "lines": [],
        "source_paid": "605.00" });
    let parsed: ImportDocument = serde_json::from_value(value).unwrap();
    assert_eq!(parsed.source_paid.as_deref(), Some("605.00"));
    let back = serde_json::to_value(&parsed).unwrap();
    assert_eq!(back["source_paid"], "605.00");
}
