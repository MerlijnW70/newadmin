#![cfg(test)]

use db::{Db, TestDb};
use documents::{Document, amounts_due, freeze, get_document, open_amount};
use kernel::TenantId;
use kernel::money::{Currency, Money};
use serde_json::{Value, json};
use sqlx::types::Uuid;

struct World {
    test_db: TestDb,
    org: Uuid,
    client: Uuid,
    numbers: u32,
}

const SELLER: &str = r#"{"legal_name": "Fictional Seller BV", "address": {"country_code": "NL"}}"#;
const BUYER: &str =
    r#"{"name": "Fictional Buyer BV", "kind": "company", "address": {"country_code": "NL"}}"#;

type Line<'a> = (&'a str, &'a str, &'a str, i32, bool);

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('alpha', 'alpha') RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name) \
                   VALUES ($1, 'company', 'Fictional Buyer BV') RETURNING id";
        let client = sqlx::query_scalar(sql).bind(org).fetch_one(pool).await;
        World {
            test_db,
            org,
            client: client.unwrap(),
            numbers: 0,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    fn tenant(&self) -> TenantId {
        TenantId::from_uuid(self.org)
    }

    async fn draft(&self, kind: &str, discount: Option<i32>, related: Option<Uuid>) -> Uuid {
        let sql = "INSERT INTO documents (organization_id, kind, client_id, locale, \
                   discount_basis_points, related_document_id, relation) \
                   VALUES ($1, $2, $3, 'nl', $4, $5, \
                   CASE WHEN $5 IS NULL THEN NULL ELSE 'credits' END) RETURNING id";
        let query = sqlx::query_scalar(sql)
            .bind(self.org)
            .bind(kind)
            .bind(self.client)
            .bind(discount)
            .bind(related);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn lines(&self, document: Uuid, lines: &[Line<'_>]) -> Vec<Uuid> {
        let mut ids = Vec::new();
        for (index, (quantity, price, category, basis_points, optional)) in lines.iter().enumerate()
        {
            let sql = "INSERT INTO document_lines (organization_id, document_id, position, \
                       description, quantity, unit, unit_price, vat_category, \
                       vat_basis_points, optional) VALUES ($1, $2, $3, 'Fictional work', \
                       $4::numeric, 'piece', $5::numeric, $6, $7, $8) RETURNING id";
            let query = sqlx::query_scalar(sql)
                .bind(self.org)
                .bind(document)
                .bind(i32::try_from(index).unwrap() + 1)
                .bind(*quantity)
                .bind(*price)
                .bind(*category)
                .bind(*basis_points)
                .bind(*optional);
            ids.push(query.fetch_one(self.db().pool()).await.unwrap());
        }
        ids
    }

    async fn tier(&self, line: Uuid, from: &str, price: &str) {
        let sql = "INSERT INTO document_line_tiers (line_id, organization_id, from_quantity, \
                   unit_price) VALUES ($1, $2, $3::numeric, $4::numeric)";
        let query = sqlx::query(sql)
            .bind(line)
            .bind(self.org)
            .bind(from)
            .bind(price);
        query.execute(self.db().pool()).await.unwrap();
    }

    async fn issue(&mut self, id: Uuid) {
        self.numbers += 1;
        let number = format!("F-{:04}", self.numbers);
        let mut tx = self.db().pool().begin().await.unwrap();
        let frozen = freeze(&mut tx, id).await.unwrap();
        let sql = "UPDATE documents SET status = 'issued', number = $2, \
                   issue_date = DATE '2026-03-01', seller = $4::jsonb, buyer = $5::jsonb, \
                   frozen_totals = $3 WHERE id = $1";
        let query = sqlx::query(sql).bind(id).bind(number).bind(frozen);
        let query = query.bind(SELLER).bind(BUYER);
        query.execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    async fn view(&self, id: Uuid) -> Document {
        get_document(self.db(), self.tenant(), id).await.unwrap()
    }

    async fn stored(&self, id: Uuid) -> Option<Value> {
        let sql = "SELECT frozen_totals FROM documents WHERE id = $1";
        let query = sqlx::query_scalar(sql).bind(id);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn sql(&self, sql: &str, id: Uuid) -> Result<(), String> {
        let query = sqlx::query(sql).bind(id);
        let result = query.execute(self.db().pool()).await;
        result.map(|_| ()).map_err(|error| error.to_string())
    }

    async fn overwrite(&self, id: Uuid, payable: &str) {
        let mut conn = self.db().pool().acquire().await.unwrap();
        let disable = "ALTER TABLE documents DISABLE TRIGGER documents_finalized_guard";
        sqlx::query(disable).execute(&mut *conn).await.unwrap();
        let sql = "UPDATE documents SET frozen_totals = \
                   jsonb_set(frozen_totals, '{payable}', to_jsonb($2::text)) WHERE id = $1";
        let query = sqlx::query(sql).bind(id).bind(payable);
        query.execute(&mut *conn).await.unwrap();
        let enable = "ALTER TABLE documents ENABLE TRIGGER documents_finalized_guard";
        sqlx::query(enable).execute(&mut *conn).await.unwrap();
    }

    async fn open(&self, invoice: Uuid) -> Money {
        let mut tx = self.db().tenant_tx(self.tenant()).await.unwrap();
        let open = open_amount(tx.conn(), invoice).await.unwrap();
        tx.commit().await.unwrap();
        open
    }

    async fn due(&self, invoice: Uuid) -> Money {
        let mut tx = self.db().tenant_tx(self.tenant()).await.unwrap();
        let due = amounts_due(tx.conn(), &[invoice]).await.unwrap();
        tx.commit().await.unwrap();
        due[&invoice]
    }
}

fn eur(cents: i64) -> Money {
    Money::from_cents(cents, Currency::Eur)
}

fn totals_of(document: &Document) -> Value {
    let mut value = serde_json::to_value(&document.totals).unwrap();
    value["optional_net"] = json!(document.optional_lines_net);
    value
}

async fn rich_invoice(w: &mut World) -> Uuid {
    let invoice = w.draft("invoice", Some(500), None).await;
    let lines = [
        ("2", "100.00", "S", 2100, false),
        ("3", "12.50", "S", 900, false),
        ("150", "1.00", "S", 2100, false),
        ("1", "40.00", "Z", 0, false),
        ("1", "75.00", "S", 2100, true),
    ];
    let ids = w.lines(invoice, &lines).await;
    w.tier(ids[2], "100", "0.80").await;
    invoice
}

#[tokio::test]
async fn e1_the_stored_totals_equal_the_view_before_issuing() {
    let mut w = World::new().await;
    let invoice = rich_invoice(&mut w).await;
    let before = w.view(invoice).await;
    assert_eq!(before.status, documents::DocumentStatus::Draft);
    assert_eq!(w.stored(invoice).await, None);
    assert_eq!(before.totals.breakdown.len(), 3);
    assert_eq!(before.optional_lines_net, "75.00");
    assert_eq!(before.lines[2].net, "120.00");
    w.issue(invoice).await;
    let stored = w.stored(invoice).await.unwrap();
    let expected = totals_of(&before);
    for field in [
        "lines_net",
        "allowance_total",
        "tax_exclusive",
        "vat_total",
        "payable",
        "breakdown",
        "optional_net",
    ] {
        assert_eq!(stored[field], expected[field], "{field}");
    }
    assert_eq!(stored, expected);
    assert_eq!(stored["payable"], "444.67");
    let after = w.view(invoice).await;
    assert_eq!(after.totals, before.totals);
    assert_eq!(after.optional_lines_net, before.optional_lines_net);
    assert_eq!(after.open_total.as_deref(), Some("444.67"));
    w.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_readers_report_the_stored_payable() {
    let mut w = World::new().await;
    let invoice = rich_invoice(&mut w).await;
    w.issue(invoice).await;
    assert_eq!(w.open(invoice).await, eur(44_467));
    assert_eq!(w.due(invoice).await, eur(44_467));
    w.overwrite(invoice, "1234.56").await;
    let view = w.view(invoice).await;
    assert_eq!(view.totals.payable, "1234.56");
    assert_eq!(view.open_total.as_deref(), Some("1234.56"));
    assert_eq!(view.lines[0].net, "200.00");
    assert_eq!(w.open(invoice).await, eur(123_456));
    assert_eq!(w.due(invoice).await, eur(123_456));
    w.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e3_stored_totals_never_change_and_issuing_needs_them() {
    let mut w = World::new().await;
    let invoice = rich_invoice(&mut w).await;
    w.issue(invoice).await;
    let stored = w.stored(invoice).await;
    let change = "UPDATE documents SET frozen_totals = \
                  jsonb_set(frozen_totals, '{payable}', '\"1.00\"') WHERE id = $1";
    let refused = w.sql(change, invoice).await.unwrap_err();
    assert!(refused.contains("immutable"), "{refused}");
    let cleared = "UPDATE documents SET frozen_totals = NULL WHERE id = $1";
    let refused = w.sql(cleared, invoice).await.unwrap_err();
    assert!(refused.contains("immutable"), "{refused}");
    assert_eq!(w.stored(invoice).await, stored);
    let draft = w.draft("invoice", None, None).await;
    w.lines(draft, &[("1", "10.00", "S", 2100, false)]).await;
    let bare = "UPDATE documents SET status = 'issued', number = 'F-0099', \
                issue_date = DATE '2026-03-02', seller = '{}'::jsonb, buyer = '{}'::jsonb \
                WHERE id = $1";
    let refused = w.sql(bare, draft).await.unwrap_err();
    assert!(refused.contains("without frozen totals"), "{refused}");
    let early = "UPDATE documents SET frozen_totals = '{}'::jsonb WHERE id = $1";
    let refused = w.sql(early, draft).await.unwrap_err();
    assert!(refused.contains("draft_consistency"), "{refused}");
    assert_eq!(w.view(draft).await.status, documents::DocumentStatus::Draft);
    w.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e4_credit_notes_are_frozen_and_count_with_their_stored_payable() {
    let mut w = World::new().await;
    let invoice = w.draft("invoice", None, None).await;
    w.lines(invoice, &[("4", "50.00", "S", 2100, false)]).await;
    w.issue(invoice).await;
    let credit = w.draft("credit_note", None, Some(invoice)).await;
    w.lines(credit, &[("-1", "50.00", "S", 2100, false)]).await;
    let draft_open = w.view(invoice).await;
    assert_eq!(draft_open.credit_notes[0].payable, "-60.50");
    assert_eq!(draft_open.open_total.as_deref(), Some("242.00"));
    w.issue(credit).await;
    let stored = w.stored(credit).await.unwrap();
    assert_eq!(stored["payable"], "-60.50");
    assert_eq!(stored, totals_of(&w.view(credit).await));
    assert_eq!(w.open(invoice).await, eur(24_200 - 6_050));
    assert_eq!(w.due(invoice).await, eur(24_200 - 6_050));
    w.overwrite(credit, "-10.00").await;
    w.overwrite(invoice, "300.00").await;
    assert_eq!(w.open(invoice).await, eur(29_000));
    assert_eq!(w.due(invoice).await, eur(29_000));
    let view = w.view(invoice).await;
    assert_eq!(view.credit_notes[0].payable, "-10.00");
    assert_eq!(view.credited_total.as_deref(), Some("-10.00"));
    assert_eq!(view.open_total.as_deref(), Some("290.00"));
    w.test_db.drop_db().await.unwrap();
}
