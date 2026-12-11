#![cfg(test)]

use std::collections::{BTreeSet, HashMap};

use db::{Db, TestDb};
use documents::{amounts_due, open_amount};
use kernel::TenantId;
use kernel::money::{Currency, Money};
use sqlx::types::Uuid;

struct World {
    test_db: TestDb,
    org: Uuid,
    client: Uuid,
    other: Uuid,
    other_client: Uuid,
    numbers: u32,
}

type Line<'a> = (&'a str, &'a str, i32);

const STANDARD: Line<'static> = ("1", "100.00", 2100);

async fn org_with_client(pool: &sqlx::PgPool, slug: &str) -> (Uuid, Uuid) {
    let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
    let org: Uuid = sqlx::query_scalar(sql)
        .bind(slug)
        .fetch_one(pool)
        .await
        .unwrap();
    let sql = "INSERT INTO clients (organization_id, kind, name) \
               VALUES ($1, 'company', 'Fictional Buyer BV') RETURNING id";
    let client = sqlx::query_scalar(sql).bind(org).fetch_one(pool).await;
    (org, client.unwrap())
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool().clone();
        let (org, client) = org_with_client(&pool, "alpha").await;
        let (other, other_client) = org_with_client(&pool, "beta").await;
        World {
            test_db,
            org,
            client,
            other,
            other_client,
            numbers: 0,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn document(
        &mut self,
        org: Uuid,
        kind: &str,
        status: &str,
        discount: Option<i32>,
        related: Option<Uuid>,
    ) -> Uuid {
        self.numbers += 1;
        let issued = status != "draft";
        let number = issued.then(|| format!("N-{:04}", self.numbers));
        let client = if org == self.org {
            self.client
        } else {
            self.other_client
        };
        let sql = "INSERT INTO documents (organization_id, kind, status, client_id, locale, \
                   discount_basis_points, number, issue_date, seller, buyer, \
                   related_document_id, relation) \
                   VALUES ($1, $2, $3, $4, 'nl', $5, $6, \
                   CASE WHEN $7 THEN DATE '2026-03-01' END, \
                   CASE WHEN $7 THEN '{}'::jsonb END, CASE WHEN $7 THEN '{}'::jsonb END, \
                   $8, CASE WHEN $8 IS NULL THEN NULL ELSE 'credits' END) RETURNING id";
        let query = sqlx::query_scalar(sql)
            .bind(org)
            .bind(kind)
            .bind(status)
            .bind(client)
            .bind(discount)
            .bind(number)
            .bind(issued)
            .bind(related);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn lines(&self, org: Uuid, document: Uuid, lines: &[Line<'_>]) -> Vec<Uuid> {
        let mut ids = Vec::new();
        for (position, (quantity, price, basis_points)) in lines.iter().enumerate() {
            let sql = "INSERT INTO document_lines (organization_id, document_id, position, \
                       description, quantity, unit, unit_price, vat_category, vat_basis_points) \
                       VALUES ($1, $2, $3, 'Fictional work', $4::numeric, 'piece', \
                       $5::numeric, CASE WHEN $6 = 0 THEN 'Z' ELSE 'S' END, $6) RETURNING id";
            let position = i32::try_from(position).unwrap() + 1;
            let id = sqlx::query_scalar(sql)
                .bind(org)
                .bind(document)
                .bind(position)
                .bind(*quantity)
                .bind(*price)
                .bind(*basis_points)
                .fetch_one(self.db().pool())
                .await
                .unwrap();
            ids.push(id);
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

    async fn invoice(&mut self, status: &str, discount: Option<i32>, lines: &[Line<'_>]) -> Uuid {
        let id = self
            .document(self.org, "invoice", status, discount, None)
            .await;
        self.lines(self.org, id, lines).await;
        id
    }

    async fn credit(&mut self, invoice: Uuid, status: &str, lines: &[Line<'_>]) -> Uuid {
        let id = self
            .document(self.org, "credit_note", status, None, Some(invoice))
            .await;
        self.lines(self.org, id, lines).await;
        id
    }

    async fn source(&self, id: Uuid, payable: &str) {
        let sql = "UPDATE documents SET source_tax_exclusive = 0, source_vat_total = 0, \
                   source_payable = $2::numeric WHERE id = $1";
        let query = sqlx::query(sql).bind(id).bind(payable);
        query.execute(self.db().pool()).await.unwrap();
    }

    async fn due(&self, ids: &[Uuid]) -> HashMap<Uuid, Money> {
        let mut tx = self
            .db()
            .tenant_tx(TenantId::from_uuid(self.org))
            .await
            .unwrap();
        let found = amounts_due(tx.conn(), ids).await.unwrap();
        tx.commit().await.unwrap();
        found
    }

    async fn open(&self, id: Uuid) -> Money {
        let mut tx = self
            .db()
            .tenant_tx(TenantId::from_uuid(self.org))
            .await
            .unwrap();
        let found = open_amount(tx.conn(), id).await.unwrap();
        tx.commit().await.unwrap();
        found
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn eur(cents: i64) -> Money {
    Money::from_cents(cents, Currency::Eur)
}

#[tokio::test]
async fn r2_amounts_due_equal_open_amount_for_every_invoice_and_skip_the_rest() {
    let mut w = World::new().await;
    let plain = w.invoice("issued", None, &[STANDARD]).await;
    let discounted = w
        .invoice("issued", Some(1000), &[STANDARD, ("3", "12.50", 900)])
        .await;
    let tiered = w.document(w.org, "invoice", "issued", None, None).await;
    let tier_lines = w.lines(w.org, tiered, &[("10", "5.00", 2100)]).await;
    w.tier(tier_lines[0], "5", "1.00").await;
    let draft = w.invoice("draft", None, &[("2", "40.00", 0)]).await;
    let empty = w.invoice("issued", None, &[]).await;
    let credited = w
        .invoice("issued", None, &[STANDARD, ("1", "50.00", 2100)])
        .await;
    w.credit(credited, "issued", &[("-1", "100.00", 2100)])
        .await;
    w.credit(credited, "issued", &[("-1", "10.00", 0)]).await;
    w.credit(credited, "draft", &[("-1", "50.00", 2100)]).await;
    let credit_note = w.credit(plain, "draft", &[("-1", "1.00", 0)]).await;
    let quote = w.document(w.org, "quote", "draft", None, None).await;
    w.lines(w.org, quote, &[STANDARD]).await;
    let foreign = w.document(w.other, "invoice", "issued", None, None).await;
    let invoices = [plain, discounted, tiered, draft, empty, credited];
    let mut ids = invoices.to_vec();
    ids.extend([credit_note, quote, foreign, Uuid::from_u128(7)]);
    let due = w.due(&ids).await;
    let keys: BTreeSet<Uuid> = due.keys().copied().collect();
    assert_eq!(keys, BTreeSet::from(invoices));
    for id in invoices {
        assert_eq!(due[&id], w.open(id).await, "{id}");
    }
    assert_eq!(due[&plain], eur(12_100));
    assert_eq!(due[&discounted], eur(14_569));
    assert_eq!(due[&tiered], eur(1_210));
    assert_eq!(due[&draft], eur(8_000));
    assert_eq!(due[&empty], eur(0));
    assert_eq!(due[&credited], eur(18_150 - 12_100 - 1_000));
    assert!(w.due(&[]).await.is_empty());
    w.drop().await;
}

#[tokio::test]
async fn r2_e4_source_payable_takes_precedence_for_an_imported_invoice() {
    let mut w = World::new().await;
    let imported = w
        .invoice("imported", None, &[("1", "82.64", 2100), ("1", "0.01", 0)])
        .await;
    let computed = w.open(imported).await;
    assert_eq!(computed, eur(10_000));
    w.source(imported, "100.01").await;
    w.credit(imported, "issued", &[("-1", "10.00", 0)]).await;
    let negative = w.invoice("imported", None, &[STANDARD]).await;
    w.source(negative, "-12.345").await;
    let due = w.due(&[imported, negative]).await;
    assert_eq!(due[&imported], eur(10_001));
    assert_eq!(due[&negative], eur(-1_235));
    assert_eq!(due.len(), 2);
    w.drop().await;
}

#[tokio::test]
async fn r2_a_credited_invoice_owes_its_payable_plus_issued_credits() {
    let mut w = World::new().await;
    let invoice = w.invoice("issued", None, &[STANDARD]).await;
    let other = w.invoice("issued", None, &[("1", "20.00", 0)]).await;
    w.credit(invoice, "issued", &[("-1", "40.00", 2100)]).await;
    w.credit(invoice, "draft", &[("-1", "60.00", 2100)]).await;
    let due = w.due(&[invoice, other]).await;
    assert_eq!(due[&invoice], eur(12_100 - 4_840));
    assert_eq!(due[&other], eur(2_000));
    w.credit(invoice, "issued", &[("-1", "60.00", 2100)]).await;
    let due = w.due(&[invoice]).await;
    assert_eq!(due[&invoice], eur(0));
    assert_eq!(due[&invoice], w.open(invoice).await);
    w.drop().await;
}

#[tokio::test]
async fn r2_a_batch_of_thirty_matches_the_per_invoice_results() {
    let mut w = World::new().await;
    let mut ids = Vec::new();
    for index in 0..30_i64 {
        let price = format!("{}.{:02}", 10 + index, index);
        let discount = (index % 3 == 0).then_some(500);
        let id = w.invoice("issued", discount, &[("2", &price, 2100)]).await;
        if index % 4 == 0 {
            w.credit(id, "issued", &[("-1", "5.00", 0)]).await;
        }
        if index % 5 == 0 {
            w.source(id, &format!("{}.99", 300 + index)).await;
        }
        ids.push(id);
    }
    let batch = w.due(&ids).await;
    assert_eq!(batch.len(), 30);
    let mut distinct = BTreeSet::new();
    for id in &ids {
        let single = w.due(&[*id]).await;
        assert_eq!(single.len(), 1);
        assert_eq!(batch[id], single[id], "{id}");
        distinct.insert(batch[id]);
    }
    assert_eq!(distinct.len(), 30);
    assert_eq!(batch[&ids[0]], eur(30_099));
    assert_eq!(batch[&ids[1]], eur(2 * 1_101 * 121 / 100));
    w.drop().await;
}
