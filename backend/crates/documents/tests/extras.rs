#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{
    AddLine, CreateDocument, Document, DocumentQuery, HeaderInput, LineInput, LineVat, RemoveLine,
    TierInput, UpdateLine, get_document, list_documents,
};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId, UserId};
use serde_json::{Value, json};
use sqlx::types::Uuid;

type Found = Vec<(String, &'static str)>;

struct World {
    test_db: TestDb,
    org: TenantId,
    other: TenantId,
    user: UserId,
    client: Uuid,
}

async fn org(pool: &sqlx::PgPool, slug: &str) -> Uuid {
    let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
    sqlx::query_scalar(sql)
        .bind(slug)
        .fetch_one(pool)
        .await
        .unwrap()
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let alpha = org(pool, "alpha").await;
        let beta = org(pool, "beta").await;
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@x.test', 'U') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name) \
                   VALUES ($1, 'company', 'Acme') RETURNING id";
        let client = sqlx::query_scalar(sql).bind(alpha).fetch_one(pool).await;
        World {
            org: TenantId::from_uuid(alpha),
            other: TenantId::from_uuid(beta),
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

    async fn add(&self, document: &Document, line: LineInput) -> AppResult<Document> {
        let add = AddLine {
            id: document.id,
            expected_version: document.version,
            line,
            position: None,
        };
        self.run(add).await
    }

    async fn update(&self, document: &Document, index: usize, line: LineInput) -> Document {
        let update = UpdateLine {
            id: document.id,
            expected_version: document.version,
            line_id: document.lines[index].id,
            line,
        };
        self.run(update).await.unwrap()
    }

    async fn visible_tiers(&self, tenant: TenantId) -> i64 {
        let mut tx = self.db().tenant_tx(tenant).await.unwrap();
        let sql = "SELECT count(*) FROM document_line_tiers";
        let count = sqlx::query_scalar(sql).fetch_one(tx.conn()).await.unwrap();
        tx.commit().await.unwrap();
        count
    }

    async fn stored_tiers(&self) -> i64 {
        let sql = "SELECT count(*) FROM document_line_tiers";
        let pool = self.db().pool();
        sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn line(quantity: &str, price: &str) -> LineInput {
    LineInput {
        description: "Bolts".into(),
        quantity: quantity.into(),
        unit: "piece".into(),
        unit_price: price.into(),
        vat: LineVat {
            category: "S".into(),
            basis_points: 2100,
        },
        kind: None,
        optional: None,
        tiers: None,
    }
}

fn tiers(pairs: &[(&str, &str)]) -> Option<Vec<TierInput>> {
    let tier = |(quantity, price): &(&str, &str)| TierInput {
        from_quantity: quantity.to_string(),
        unit_price: price.to_string(),
    };
    Some(pairs.iter().map(tier).collect())
}

fn staffel(quantity: &str) -> LineInput {
    LineInput {
        tiers: tiers(&[("100", "0.90"), ("1000", "0.75")]),
        ..line(quantity, "1.00")
    }
}

fn optional(price: &str) -> LineInput {
    LineInput {
        optional: Some(true),
        ..line("1", price)
    }
}

fn discount(price: &str) -> LineInput {
    LineInput {
        kind: Some("discount".into()),
        ..line("1", price)
    }
}

fn fields<T: std::fmt::Debug>(result: AppResult<T>) -> Found {
    let Err(AppError::Validation { fields }) = result else {
        unreachable!("{result:?}")
    };
    fields
        .into_iter()
        .map(|f| (f.field, f.code.as_str()))
        .collect()
}

fn pairs(expected: &[(&str, &'static str)]) -> Found {
    expected.iter().map(|(f, c)| (f.to_string(), *c)).collect()
}

fn priced(document: &Document) -> Value {
    let line = serde_json::to_value(&document.lines[0]).unwrap();
    json!([line["effective_unit_price"], line["net"], line["next_tier"]])
}

fn tier(quantity: &str, price: &str) -> Value {
    json!({ "from_quantity": quantity, "unit_price": price })
}

#[tokio::test]
async fn e1_tiers_pick_the_effective_price_and_the_next_tier() {
    let w = World::new().await;
    let document = w.document("invoice").await;
    let document = w.add(&document, staffel("250")).await.unwrap();
    let expected = json!(["0.9", "225.00", tier("1000", "0.75")]);
    assert_eq!(priced(&document), expected);
    let listed = serde_json::to_value(&document.lines[0].tiers).unwrap();
    assert_eq!(listed, json!([tier("100", "0.9"), tier("1000", "0.75")]));
    assert_eq!(document.lines[0].unit_price, "1");
    assert_eq!(document.totals.lines_net, "225.00");
    let document = w.update(&document, 0, staffel("1000")).await;
    assert_eq!(priced(&document), json!(["0.75", "750.00", null]));
    let document = w.update(&document, 0, staffel("99")).await;
    assert_eq!(priced(&document), json!(["1", "99.00", tier("100", "0.9")]));
    let read = get_document(w.db(), w.org, document.id).await.unwrap();
    assert_eq!(read, document);
    w.drop().await;
}

#[tokio::test]
async fn e2_tier_errors_come_back_in_one_validation_error() {
    let w = World::new().await;
    let document = w.document("quote").await;
    let input = LineInput {
        tiers: tiers(&[("100", "0.90"), ("100", "0.80"), ("0", "1"), ("x", "y")]),
        ..line("1", "1")
    };
    let expected = pairs(&[
        ("line.tiers[2].from_quantity", "invalid_quantity"),
        ("line.tiers[3].from_quantity", "invalid_quantity"),
        ("line.tiers[3].unit_price", "invalid_price"),
        ("line.tiers", "tiers_not_ascending"),
    ]);
    assert_eq!(fields(w.add(&document, input).await), expected);
    let quantities: Vec<String> = (1..=21).map(|n| n.to_string()).collect();
    let many: Vec<(&str, &str)> = quantities.iter().map(|q| (q.as_str(), "1")).collect();
    let input = LineInput {
        tiers: tiers(&many),
        ..line("1", "1")
    };
    let expected = pairs(&[("line.tiers", "too_many_tiers")]);
    assert_eq!(fields(w.add(&document, input).await), expected);
    let input = LineInput {
        tiers: tiers(&[("10", "-1")]),
        ..discount("-5")
    };
    let expected = pairs(&[("line.tiers", "tiers_not_allowed")]);
    assert_eq!(fields(w.add(&document, input).await), expected);
    assert_eq!(w.stored_tiers().await, 0);
    w.drop().await;
}

#[tokio::test]
async fn e3_optional_lines_stay_out_of_the_totals() {
    let w = World::new().await;
    let document = w.document("quote").await;
    let document = w.add(&document, line("1", "100.00")).await.unwrap();
    let document = w.add(&document, optional("50.00")).await.unwrap();
    assert_eq!(document.totals.payable, "121.00");
    assert_eq!(document.totals.lines_net, "100.00");
    assert_eq!(document.optional_lines_net, "50.00");
    assert!(document.lines[1].optional);
    assert!(!document.lines[0].optional);
    let page = list_documents(w.db(), w.org, DocumentQuery::default()).await;
    assert_eq!(page.unwrap().documents[0].payable, "121.00");
    let document = w.update(&document, 1, line("1", "50.00")).await;
    assert_eq!(document.totals.payable, "181.50");
    assert_eq!(document.optional_lines_net, "0.00");
    let invoice = w.document("invoice").await;
    let expected = pairs(&[("line.optional", "optional_not_allowed")]);
    assert_eq!(fields(w.add(&invoice, optional("50.00")).await), expected);
    w.drop().await;
}

#[tokio::test]
async fn e4_discount_lines_lower_the_totals() {
    let w = World::new().await;
    let document = w.document("invoice").await;
    let document = w.add(&document, line("1", "200.00")).await.unwrap();
    let document = w.add(&document, discount("-50.00")).await.unwrap();
    assert_eq!(document.lines[1].kind, "discount");
    assert_eq!(document.lines[0].kind, "item");
    assert_eq!(document.lines[1].net, "-50.00");
    assert_eq!(document.totals.lines_net, "150.00");
    assert_eq!(document.totals.vat_total, "31.50");
    assert_eq!(document.totals.payable, "181.50");
    let expected = pairs(&[("line.unit_price", "discount_must_be_negative")]);
    assert_eq!(fields(w.add(&document, discount("50.00")).await), expected);
    let quote = w.document("quote").await;
    let both = LineInput {
        optional: Some(true),
        ..discount("-50.00")
    };
    let expected = pairs(&[("line.optional", "optional_not_allowed")]);
    assert_eq!(fields(w.add(&quote, both).await), expected);
    w.drop().await;
}

#[tokio::test]
async fn e5_an_update_without_tiers_removes_them() {
    let w = World::new().await;
    let document = w.document("quote").await;
    let document = w.add(&document, staffel("250")).await.unwrap();
    assert_eq!(w.stored_tiers().await, 2);
    let replaced = LineInput {
        tiers: tiers(&[("500", "0.80")]),
        ..line("600", "1.00")
    };
    let document = w.update(&document, 0, replaced).await;
    assert_eq!(priced(&document), json!(["0.8", "480.00", null]));
    assert_eq!(w.stored_tiers().await, 1);
    let document = w.update(&document, 0, line("250", "1.00")).await;
    assert_eq!(document.lines[0].effective_unit_price, "1");
    assert_eq!(document.lines[0].net, "250.00");
    assert!(document.lines[0].tiers.is_empty());
    assert_eq!(document.lines[0].next_tier, None);
    assert_eq!(w.stored_tiers().await, 0);
    w.drop().await;
}

#[tokio::test]
async fn e6_tiers_are_isolated_per_tenant_and_cascade_with_their_line() {
    let w = World::new().await;
    let document = w.document("quote").await;
    let document = w.add(&document, staffel("250")).await.unwrap();
    assert_eq!(w.visible_tiers(w.org).await, 2);
    assert_eq!(w.visible_tiers(w.other).await, 0);
    let read = get_document(w.db(), w.other, document.id).await;
    assert_eq!(read, Err(AppError::NotFound));
    let remove = RemoveLine {
        id: document.id,
        expected_version: document.version,
        line_id: document.lines[0].id,
    };
    let document = w.run(remove).await.unwrap();
    assert!(document.lines.is_empty());
    assert_eq!(w.stored_tiers().await, 0);
    w.drop().await;
}
