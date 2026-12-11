#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{
    AddLine, CreateDocument, Document, HeaderInput, LineInput, LineVat, MoveLine, RemoveLine, Unit,
    UpdateLine, get_document,
};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId, UserId};
use serde_json::Value;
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
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@x.test', 'U') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name) \
                   VALUES ($1, 'company', 'Acme') RETURNING id";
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

    async fn document(&self) -> Document {
        let header = HeaderInput {
            client_id: self.client,
            locale: None,
            discount_basis_points: None,
            notes: None,
            buyer_reference: None,
        };
        let kind = "quote".into();
        self.run(CreateDocument { kind, header }).await.unwrap()
    }

    async fn add(&self, document: &Document, text: &str, position: Option<u32>) -> Document {
        let add = AddLine {
            id: document.id,
            expected_version: document.version,
            line: line(text),
            position,
        };
        self.run(add).await.unwrap()
    }

    async fn line_count(&self) -> i64 {
        let sql = "SELECT count(*) FROM document_lines";
        sqlx::query_scalar(sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn line(text: &str) -> LineInput {
    LineInput {
        description: text.into(),
        quantity: "1".into(),
        unit: "hour".into(),
        unit_price: "10.00".into(),
        vat: LineVat {
            category: "S".into(),
            basis_points: 2100,
        },
        kind: None,
        optional: None,
        tiers: None,
    }
}

fn order(document: &Document) -> Vec<(i32, String)> {
    let lines = document.lines.iter();
    lines.map(|l| (l.position, l.description.clone())).collect()
}

fn expect(texts: &[&str]) -> Vec<(i32, String)> {
    let numbered = texts.iter().enumerate();
    numbered
        .map(|(i, t)| (i as i32 + 1, t.to_string()))
        .collect()
}

fn line_id(document: &Document, text: &str) -> Uuid {
    let found = document.lines.iter().find(|l| l.description == text);
    found.unwrap().id
}

fn moved(document: &Document, text: &str, position: u32) -> MoveLine {
    MoveLine {
        id: document.id,
        expected_version: document.version,
        line_id: line_id(document, text),
        position,
    }
}

#[tokio::test]
async fn e5_positions_stay_contiguous() {
    let w = World::new().await;
    let mut document = w.document().await;
    for text in ["A", "B", "C"] {
        document = w.add(&document, text, None).await;
    }
    assert_eq!(order(&document), expect(&["A", "B", "C"]));
    document = w.add(&document, "D", Some(2)).await;
    assert_eq!(order(&document), expect(&["A", "D", "B", "C"]));
    document = w.run(moved(&document, "C", 1)).await.unwrap();
    assert_eq!(order(&document), expect(&["C", "A", "D", "B"]));
    let remove = RemoveLine {
        id: document.id,
        expected_version: document.version,
        line_id: line_id(&document, "A"),
    };
    document = w.run(remove).await.unwrap();
    assert_eq!(order(&document), expect(&["C", "D", "B"]));
    document = w.run(moved(&document, "C", 99)).await.unwrap();
    assert_eq!(order(&document), expect(&["D", "B", "C"]));
    document = w.run(moved(&document, "C", 2)).await.unwrap();
    assert_eq!(order(&document), expect(&["D", "C", "B"]));
    document = w.run(moved(&document, "D", 0)).await.unwrap();
    assert_eq!(order(&document), expect(&["D", "C", "B"]));
    document = w.run(moved(&document, "D", 3)).await.unwrap();
    assert_eq!(order(&document), expect(&["C", "B", "D"]));
    document = w.add(&document, "E", Some(9)).await;
    document = w.add(&document, "F", Some(1)).await;
    assert_eq!(order(&document), expect(&["F", "C", "B", "D", "E"]));
    assert_eq!(document.version, 13);
    assert_eq!(document.totals.payable, "60.50");
    let read = get_document(w.db(), w.org, document.id).await.unwrap();
    assert_eq!(read, document);
    w.drop().await;
}

#[tokio::test]
async fn e5_update_line_keeps_its_position() {
    let w = World::new().await;
    let mut document = w.document().await;
    for text in ["A", "B"] {
        document = w.add(&document, text, None).await;
    }
    let mut changed = line("B2");
    changed.quantity = "3.5".into();
    changed.unit = "day".into();
    changed.unit_price = "0.5".into();
    changed.vat = LineVat {
        category: "Z".into(),
        basis_points: 0,
    };
    let update = UpdateLine {
        id: document.id,
        expected_version: document.version,
        line_id: line_id(&document, "B"),
        line: changed,
    };
    let updated = w.run(update).await.unwrap();
    assert_eq!(order(&updated), expect(&["A", "B2"]));
    let second = &updated.lines[1];
    assert_eq!(second.id, document.lines[1].id);
    assert_eq!((second.quantity.as_str(), second.unit), ("3.5", Unit::Day));
    assert_eq!(
        (second.unit_price.as_str(), second.net.as_str()),
        ("0.5", "1.75")
    );
    assert_eq!(
        (second.vat.category.as_str(), second.vat.basis_points),
        ("Z", 0)
    );
    assert_eq!(updated.totals.payable, "13.85");
    let sql = "SELECT input::text FROM audit_log WHERE command = 'documents.update_line'";
    let audit: String = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    let audit: Value = serde_json::from_str(&audit).unwrap();
    assert_eq!(audit["input"]["line"]["quantity"], "3.5");
    assert_eq!(audit["input"]["line"]["unit_price"], "0.5");
    assert_eq!(audit["output"], serde_json::to_value(&updated).unwrap());
    w.drop().await;
}

#[tokio::test]
async fn e6_stale_versions_and_foreign_lines_are_refused() {
    let w = World::new().await;
    let document = w.document().await;
    let first = w.add(&document, "A", None).await;
    assert_eq!(first.version, 2);
    let again = AddLine {
        id: document.id,
        expected_version: document.version,
        line: line("B"),
        position: None,
    };
    assert_eq!(w.run(again).await.unwrap_err().code(), "stale_version");
    assert_eq!(w.line_count().await, 1);
    let other = w.add(&w.document().await, "X", None).await;
    let foreign = line_id(&other, "X");
    let update = UpdateLine {
        id: first.id,
        expected_version: first.version,
        line_id: foreign,
        line: line("Y"),
    };
    assert_eq!(w.run(update).await, Err(AppError::NotFound));
    let remove = RemoveLine {
        id: first.id,
        expected_version: first.version,
        line_id: foreign,
    };
    assert_eq!(w.run(remove).await, Err(AppError::NotFound));
    let mut shift = moved(&first, "A", 1);
    shift.line_id = foreign;
    assert_eq!(w.run(shift).await, Err(AppError::NotFound));
    let missing = AddLine {
        id: Uuid::new_v4(),
        expected_version: 1,
        line: line("Z"),
        position: None,
    };
    assert_eq!(w.run(missing).await, Err(AppError::NotFound));
    let stale = MoveLine {
        expected_version: document.version,
        ..moved(&first, "A", 1)
    };
    assert_eq!(w.run(stale).await.unwrap_err().code(), "stale_version");
    let unchanged = get_document(w.db(), w.org, first.id).await.unwrap();
    assert_eq!(unchanged, first);
    assert_eq!(get_document(w.db(), w.org, other.id).await.unwrap(), other);
    w.drop().await;
}

fn moved_other(document: &Document) -> MoveLine {
    MoveLine {
        id: document.id,
        expected_version: document.version,
        line_id: Uuid::new_v4(),
        position: 1,
    }
}

#[tokio::test]
async fn e7_the_501st_line_is_refused() {
    let w = World::new().await;
    let document = w.document().await;
    let sql = "INSERT INTO document_lines (organization_id, document_id, position, description, \
               quantity, unit, unit_price, vat_category, vat_basis_points) \
               SELECT $1, $2, n, 'L' || n, 1, 'piece', 1, 'S', 2100 \
               FROM generate_series(1, 499) AS n";
    sqlx::query(sql)
        .bind(w.org.as_uuid())
        .bind(document.id)
        .execute(w.db().pool())
        .await
        .unwrap();
    let full = w.add(&document, "Last", None).await;
    assert_eq!(full.lines.len(), 500);
    assert_eq!(full.lines[499].position, 500);
    let extra = AddLine {
        id: full.id,
        expected_version: full.version,
        line: line("Extra"),
        position: Some(1),
    };
    let refused = w.run(extra).await.unwrap_err();
    assert_eq!(refused.code(), "too_many_lines");
    assert_eq!(refused.status_code(), 409);
    assert_eq!(w.line_count().await, 500);
    assert_eq!(get_document(w.db(), w.org, full.id).await.unwrap(), full);
    assert_eq!(w.run(moved_other(&full)).await, Err(AppError::NotFound));
    w.drop().await;
}
