#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{
    AddLine, CreateDocument, Document, HeaderInput, LineInput, LineVat, TierInput, UpdateLine,
    amount_too_large, get_document,
};
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, TenantId, UserId};
use sqlx::types::Uuid;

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
        let sql = "INSERT INTO users (email, display_name) \
                   VALUES ('owner@example.com', 'Owner') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name) \
                   VALUES ($1, 'company', 'Fictional Buyer BV') RETURNING id";
        let client = sqlx::query_scalar(sql).bind(org).fetch_one(pool).await;
        World {
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
            client: client.unwrap(),
            test_db,
        }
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

    async fn document(&self, kind: &str) -> Document {
        let header = HeaderInput {
            client_id: self.client,
            locale: None,
            discount_basis_points: None,
            notes: None,
            buyer_reference: None,
        };
        let kind = kind.into();
        self.run(CreateDocument { kind, header }).await.unwrap()
    }

    async fn current(&self, id: Uuid) -> Document {
        get_document(self.db(), self.org, id).await.unwrap()
    }

    async fn add(&self, id: Uuid, line: LineInput) -> AppResult<Document> {
        let version = self.current(id).await.version;
        let add = AddLine {
            id,
            expected_version: version,
            line,
            position: None,
        };
        self.run(add).await
    }

    async fn update(&self, id: Uuid, line_id: Uuid, line: LineInput) -> AppResult<Document> {
        let version = self.current(id).await.version;
        let update = UpdateLine {
            id,
            expected_version: version,
            line_id,
            line,
        };
        self.run(update).await
    }
}

fn line(quantity: &str, price: &str, category: &str, basis_points: u32) -> LineInput {
    LineInput {
        description: "Fictional work".into(),
        quantity: quantity.into(),
        unit: "piece".into(),
        unit_price: price.into(),
        vat: LineVat {
            category: category.into(),
            basis_points,
        },
        kind: None,
        optional: None,
        tiers: None,
    }
}

fn nets(document: &Document) -> Vec<String> {
    document.lines.iter().map(|l| l.net.clone()).collect()
}

#[tokio::test]
async fn e5_a_line_past_the_maximum_is_refused_and_nothing_is_written() {
    let w = World::new().await;
    let invoice = w.document("invoice").await;
    let huge = w
        .add(invoice.id, line("1000000000", "100000000", "Z", 0))
        .await;
    assert_eq!(huge.unwrap_err(), amount_too_large());
    let after = w.current(invoice.id).await;
    assert!(after.lines.is_empty());
    assert_eq!(after.version, invoice.version);
    let over = w.add(invoice.id, line("1", "1000000000.00", "Z", 0)).await;
    assert_eq!(over.unwrap_err(), amount_too_large());
    let max = w.add(invoice.id, line("1", "999999999.99", "Z", 0)).await;
    assert_eq!(max.unwrap().totals.payable, "999999999.99");
    w.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e5_the_line_that_passes_the_sum_is_refused_and_earlier_lines_remain() {
    let w = World::new().await;
    let invoice = w.document("invoice").await;
    let first = w.add(invoice.id, line("1", "600000000.00", "Z", 0)).await;
    let first = first.unwrap();
    let second = w.add(invoice.id, line("1", "300000000.00", "Z", 0)).await;
    assert_eq!(nets(&second.unwrap()), ["600000000.00", "300000000.00"]);
    let third = w.add(invoice.id, line("1", "100000000.00", "Z", 0)).await;
    assert_eq!(third.unwrap_err(), amount_too_large());
    let kept = w.current(invoice.id).await;
    assert_eq!(nets(&kept), ["600000000.00", "300000000.00"]);
    assert_eq!(kept.totals.payable, "900000000.00");
    let taxed = w.add(invoice.id, line("1", "90000000.00", "S", 2100)).await;
    assert_eq!(taxed.unwrap_err(), amount_too_large());
    let line_id = first.lines[0].id;
    let raised = w
        .update(invoice.id, line_id, line("1", "700000000.00", "Z", 0))
        .await;
    assert_eq!(raised.unwrap_err(), amount_too_large());
    assert_eq!(nets(&w.current(invoice.id).await), nets(&kept));
    let lowered = w
        .update(invoice.id, line_id, line("1", "100000000.00", "Z", 0))
        .await;
    assert_eq!(lowered.unwrap().totals.payable, "400000000.00");
    w.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e5_tiers_and_optional_lines_are_held_to_the_maximum() {
    let w = World::new().await;
    let quote = w.document("quote").await;
    let mut tiered = line("10", "1.00", "Z", 0);
    tiered.tiers = Some(vec![TierInput {
        from_quantity: "10".into(),
        unit_price: "100000000.00".into(),
    }]);
    let refused = w.add(quote.id, tiered.clone()).await;
    assert_eq!(refused.unwrap_err(), amount_too_large());
    let plain = w.add(quote.id, line("10", "1.00", "Z", 0)).await.unwrap();
    let line_id = plain.lines[0].id;
    let raised = w.update(quote.id, line_id, tiered).await;
    assert_eq!(raised.unwrap_err(), amount_too_large());
    let kept = w.current(quote.id).await;
    assert_eq!(nets(&kept), ["10.00"]);
    assert!(kept.lines[0].tiers.is_empty());
    let mut optional = line("1", "1000000000.00", "Z", 0);
    optional.optional = Some(true);
    let refused = w.add(quote.id, optional).await;
    assert_eq!(refused.unwrap_err(), amount_too_large());
    assert_eq!(nets(&w.current(quote.id).await), ["10.00"]);
    w.test_db.drop_db().await.unwrap();
}
