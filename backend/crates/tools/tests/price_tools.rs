#![cfg(test)]

use db::{Db, TestDb};
use documents::price_history::INVALID_LIMIT;
use documents::unit::INVALID_UNIT;
use documents::{LineVat, PriceEntry, PriceQuery, Unit, price_history};
use kernel::Code;
use kernel::codes::INVALID_LENGTH;
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, Permission, TenantId};
use kernel::{FieldError, UserId};
use serde_json::{Value, json};
use sqlx::types::Uuid;
use tools::{Effect, dispatch, registry, tool, tools_for};

const NAME: &str = "documents.price_history";
const DESCRIPTION: &str = "Look up prices this organization charged before for similar lines, \
     most recent first. Use it before setting any unit price.";

type Line<'a> = (&'a str, &'a str, &'a str, &'a str);

struct Doc<'a> {
    org: Uuid,
    client: Uuid,
    kind: &'a str,
    status: &'a str,
    number: &'a str,
    date: &'a str,
    related: Option<Uuid>,
}

struct World {
    test_db: TestDb,
    org: TenantId,
    user: UserId,
    bakery: Uuid,
    studio: Uuid,
    invoice: Uuid,
    second: Uuid,
    sent: Uuid,
    accepted: Uuid,
}

async fn one(db: &Db, sql: &str) -> Uuid {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

async fn client(db: &Db, org: Uuid, name: &str) -> Uuid {
    let sql = format!(
        "INSERT INTO clients (organization_id, kind, name) VALUES ('{org}', 'company', '{name}') \
         RETURNING id"
    );
    one(db, &sql).await
}

async fn document(db: &Db, doc: Doc<'_>, lines: &[Line<'_>]) -> Uuid {
    let (org, client, kind) = (doc.org, doc.client, doc.kind);
    let relation = doc.related.map_or("NULL, NULL".to_string(), |related| {
        format!("'{related}', 'credits'")
    });
    let sql = format!(
        "INSERT INTO documents (organization_id, kind, client_id, locale, related_document_id, \
         relation) VALUES ('{org}', '{kind}', '{client}', 'nl', {relation}) RETURNING id"
    );
    let id = one(db, &sql).await;
    for (position, (description, unit, price, line_kind)) in lines.iter().enumerate() {
        let sql = format!(
            "INSERT INTO document_lines (organization_id, document_id, position, description, \
             quantity, unit, unit_price, vat_category, vat_basis_points, kind) VALUES ('{org}', \
             '{id}', {}, '{description}', 1, '{unit}', {price}, 'S', 2100, '{line_kind}')",
            position + 1
        );
        sqlx::query(&sql).execute(db.pool()).await.unwrap();
    }
    if doc.status != "draft" {
        let mut conn = db.pool().acquire().await.unwrap();
        let frozen = documents::freeze(&mut conn, id).await.unwrap();
        let sql = format!(
            "UPDATE documents SET status = '{}', number = '{}', issue_date = DATE '{}', \
             seller = '{{}}'::jsonb, buyer = '{{}}'::jsonb, frozen_totals = $1 WHERE id = '{id}'",
            doc.status, doc.number, doc.date
        );
        let query = sqlx::query(&sql).bind(frozen);
        query.execute(&mut *conn).await.unwrap();
    }
    id
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let db = test_db.db();
        let org = one(
            db,
            "INSERT INTO organizations (name, slug) VALUES ('Alpha', 'alpha') RETURNING id",
        )
        .await;
        let other = one(
            db,
            "INSERT INTO organizations (name, slug) VALUES ('Beta', 'beta') RETURNING id",
        )
        .await;
        let sql = "INSERT INTO users (email, display_name) VALUES ('price@example.com', 'P') \
                   RETURNING id";
        let user = UserId::from_uuid(one(db, sql).await);
        let bakery = client(db, org, "Fictional Bakery BV").await;
        let studio = client(db, org, "Fictional Studio BV").await;
        let stranger = client(db, other, "Fictional Other BV").await;
        let doc = |client, kind, status, number, date| Doc {
            org,
            client,
            kind,
            status,
            number,
            date,
            related: None,
        };
        let invoice_lines = [
            ("Advies op locatie", "hour", "85.0000", "item"),
            ("Korting advies vaste klant", "hour", "-10", "discount"),
            ("Workshop broodbakken", "piece", "450", "item"),
        ];
        let invoice = doc(bakery, "invoice", "issued", "F-2026-0001", "2026-03-01");
        let invoice = document(db, invoice, &invoice_lines).await;
        let second = doc(studio, "invoice", "issued", "F-2026-0002", "2026-03-01");
        let second = document(db, second, &[("Advies telefonisch", "day", "600", "item")]).await;
        let accepted = doc(bakery, "quote", "accepted", "O-2026-0002", "2026-02-01");
        let accepted_lines = [
            ("Advies", "hour", "80", "item"),
            ("Ontwerp logo", "lump_sum", "300", "item"),
        ];
        let accepted = document(db, accepted, &accepted_lines).await;
        let sent = doc(studio, "quote", "sent", "O-2026-0001", "2026-04-01");
        let sent = document(db, sent, &[("Advies op afstand", "hour", "90", "item")]).await;
        let draft = doc(bakery, "invoice", "draft", "", "");
        document(db, draft, &[("Advies concept", "hour", "70", "item")]).await;
        let declined = doc(bakery, "quote", "declined", "O-2026-0003", "2026-05-02");
        document(db, declined, &[("Advies afgewezen", "hour", "60", "item")]).await;
        let credit = Doc {
            related: Some(invoice),
            ..doc(bakery, "credit_note", "issued", "C-2026-0001", "2026-05-01")
        };
        document(db, credit, &[("Advies credit", "hour", "85", "item")]).await;
        let foreign = Doc {
            org: other,
            ..doc(stranger, "invoice", "issued", "F-2026-0009", "2026-06-01")
        };
        document(db, foreign, &[("Advies extern", "hour", "99", "item")]).await;
        World {
            test_db,
            org: TenantId::from_uuid(org),
            user,
            bakery,
            studio,
            invoice,
            second,
            sent,
            accepted,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn history(&self, query: PriceQuery) -> AppResult<Vec<PriceEntry>> {
        price_history(self.db(), self.org, query).await
    }

    async fn search(&self, text: &str) -> Vec<(String, String)> {
        let query = PriceQuery {
            text: text.into(),
            ..PriceQuery::default()
        };
        let found = self.history(query).await.unwrap();
        found
            .into_iter()
            .map(|entry| (entry.document_number, entry.unit_price))
            .collect()
    }

    async fn tool(&self, role: R, input: Value) -> AppResult<Value> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Ai,
        };
        dispatch(self.db(), actor, self.org, role, NAME, input).await
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn pairs(found: &[(&str, &str)]) -> Vec<(String, String)> {
    found
        .iter()
        .map(|(number, price)| (number.to_string(), price.to_string()))
        .collect()
}

fn field(name: &str, code: Code, message: &str) -> FieldError {
    FieldError {
        field: name.into(),
        code,
        detail: None,
        message: message.into(),
    }
}

fn query(text: &str, unit: Option<&str>, limit: Option<i64>) -> PriceQuery {
    PriceQuery {
        text: text.into(),
        client_id: None,
        unit: unit.map(str::to_string),
        limit,
    }
}

#[tokio::test]
async fn r1_only_issued_invoices_and_sent_or_accepted_quotes_count_newest_first() {
    let w = World::new().await;
    let expected = pairs(&[
        ("O-2026-0001", "90"),
        ("F-2026-0002", "600"),
        ("F-2026-0001", "85"),
        ("O-2026-0002", "80"),
    ]);
    assert_eq!(w.search("advies").await, expected);
    assert_eq!(w.search("korting").await, pairs(&[]));
    assert_eq!(w.search("concept").await, pairs(&[]));
    assert_eq!(w.search("credit").await, pairs(&[]));
    assert_eq!(w.search("afgewezen").await, pairs(&[]));
    assert_eq!(w.search("extern").await, pairs(&[]));
    w.drop().await;
}

#[tokio::test]
async fn r1_an_entry_carries_its_line_and_document() {
    let w = World::new().await;
    let found = w.history(query("locatie", None, None)).await.unwrap();
    let expected = PriceEntry {
        description: "Advies op locatie".into(),
        unit: Unit::Hour,
        unit_price: "85".into(),
        vat: LineVat {
            category: "S".into(),
            basis_points: 2100,
        },
        kind: "item".into(),
        document_id: w.invoice,
        document_number: "F-2026-0001".into(),
        document_kind: documents::DocumentKind::Invoice,
        document_date: "2026-03-01".into(),
        client_id: w.bakery,
    };
    assert_eq!(found, vec![expected]);
    let quote = w.history(query("afstand", None, None)).await.unwrap();
    assert_eq!(quote[0].document_kind, documents::DocumentKind::Quote);
    assert_eq!(quote[0].document_id, w.sent);
    w.drop().await;
}

#[tokio::test]
async fn r1_every_word_of_three_or_more_characters_must_occur_in_any_case() {
    let w = World::new().await;
    let locatie = pairs(&[("F-2026-0001", "85")]);
    assert_eq!(w.search("ADVIES Locatie").await, locatie);
    assert_eq!(w.search("advies, locatie!").await, locatie);
    assert_eq!(w.search("op locatie").await, locatie);
    assert_eq!(w.search("advies locatie extra").await, pairs(&[]));
    assert_eq!(w.search("dvi").await.len(), 4);
    assert_eq!(w.search("op").await.len(), 6);
    assert_eq!(
        w.search("logo ontwerp").await,
        pairs(&[("O-2026-0002", "300")])
    );
    w.drop().await;
}

#[tokio::test]
async fn r1_client_and_unit_filters_narrow_the_result() {
    let w = World::new().await;
    let studio = PriceQuery {
        client_id: Some(w.studio),
        ..query("advies", None, None)
    };
    let found = w.history(studio).await.unwrap();
    let ids: Vec<Uuid> = found.iter().map(|entry| entry.document_id).collect();
    assert_eq!(ids, [w.sent, w.second]);
    let days = w.history(query("advies", Some("day"), None)).await.unwrap();
    assert_eq!(days.len(), 1);
    assert_eq!(days[0].unit, Unit::Day);
    let both = PriceQuery {
        client_id: Some(w.bakery),
        ..query("advies", Some("hour"), None)
    };
    let ids: Vec<Uuid> = w
        .history(both)
        .await
        .unwrap()
        .iter()
        .map(|e| e.document_id)
        .collect();
    assert_eq!(ids, [w.invoice, w.accepted]);
    w.drop().await;
}

#[tokio::test]
async fn r1_the_limit_is_one_to_twenty() {
    let w = World::new().await;
    let two = w.history(query("advies", None, Some(2))).await.unwrap();
    assert_eq!(two.len(), 2);
    assert_eq!(two[0].document_number, "O-2026-0001");
    assert_eq!(
        w.history(query("op", None, Some(1))).await.unwrap().len(),
        1
    );
    assert_eq!(
        w.history(query("op", None, Some(20))).await.unwrap().len(),
        6
    );
    let limit = field("limit", INVALID_LIMIT, "Limit must be 1 to 20");
    for bad in [0, 21, -1] {
        let refused = w.history(query("advies", None, Some(bad))).await;
        let expected = AppError::Validation {
            fields: vec![limit.clone()],
        };
        assert_eq!(refused, Err(expected), "{bad}");
    }
    w.drop().await;
}

#[tokio::test]
async fn r1_the_default_limit_is_ten() {
    let w = World::new().await;
    let doc = Doc {
        org: w.org.as_uuid(),
        client: w.bakery,
        kind: "invoice",
        status: "issued",
        number: "F-2026-0100",
        date: "2026-07-01",
        related: None,
    };
    let lines: Vec<(String, String)> = (1..=12)
        .map(|n| (format!("Uur advies {n}"), format!("{n}")))
        .collect();
    let lines: Vec<Line<'_>> = lines
        .iter()
        .map(|(description, price)| (description.as_str(), "hour", price.as_str(), "item"))
        .collect();
    document(w.db(), doc, &lines).await;
    assert_eq!(w.search("advies").await.len(), 10);
    let all = w.history(query("advies", None, Some(20))).await.unwrap();
    assert_eq!(all.len(), 16);
    let prices: Vec<&str> = all[..3].iter().map(|e| e.unit_price.as_str()).collect();
    assert_eq!(prices, ["1", "2", "3"]);
    w.drop().await;
}

#[tokio::test]
async fn r2_input_errors_are_field_errors() {
    let w = World::new().await;
    let length = field("text", INVALID_LENGTH, "Text must be 1 to 200 characters");
    let unit = field("unit", INVALID_UNIT, "Unit is not known");
    let limit = field("limit", INVALID_LIMIT, "Limit must be 1 to 20");
    for text in ["", "   ", &"a".repeat(201)] {
        let refused = w.history(query(text, None, None)).await;
        let expected = AppError::Validation {
            fields: vec![length.clone()],
        };
        assert_eq!(refused, Err(expected), "{text}");
    }
    let edge = format!("  {}  ", "a".repeat(200));
    assert_eq!(w.history(query(&edge, None, None)).await, Ok(vec![]));
    let all = w.history(query("", Some("bucket"), Some(30))).await;
    let expected = AppError::Validation {
        fields: vec![length, unit, limit],
    };
    assert_eq!(all, Err(expected.clone()));
    let input = json!({ "text": "", "unit": "bucket", "limit": 30 });
    assert_eq!(w.tool(R::Owner, input).await, Err(expected));
    let missing = w
        .tool(R::Owner, json!({ "unit": "hour" }))
        .await
        .unwrap_err();
    assert_eq!(missing.code(), "invalid_tool_input");
    w.drop().await;
}

#[tokio::test]
async fn r2_the_tool_returns_the_entries_to_every_reader_role() {
    let w = World::new().await;
    let input = json!({ "text": "advies", "client_id": w.bakery, "unit": "hour", "limit": 1 });
    for role in [R::Owner, R::Admin, R::Member, R::Bookkeeper, R::ReadOnly] {
        let output = w.tool(role, input.clone()).await.unwrap();
        let expected = json!([{
            "description": "Advies op locatie",
            "unit": "hour",
            "unit_price": "85",
            "vat": { "category": "S", "basis_points": 2100 },
            "kind": "item",
            "document_id": w.invoice,
            "document_number": "F-2026-0001",
            "document_kind": "invoice",
            "document_date": "2026-03-01",
            "client_id": w.bakery,
        }]);
        assert_eq!(output, expected, "{role:?}");
    }
    w.drop().await;
}

#[test]
fn r2_the_tool_is_a_registered_read_tool_for_reader_roles() {
    let spec = tool(NAME).unwrap();
    assert_eq!(spec.description, DESCRIPTION);
    assert_eq!(spec.effect, Effect::Read);
    assert_eq!(spec.permission, Permission::DocumentsRead);
    assert!(!spec.auto_allowed);
    assert_eq!(spec.input_schema["required"], json!(["text"]));
    for field in ["text", "client_id", "unit", "limit"] {
        assert!(
            spec.input_schema["properties"][field].is_object(),
            "{field}"
        );
    }
    let named = registry().iter().filter(|spec| spec.name == NAME).count();
    assert_eq!(named, 1);
    for role in [R::Owner, R::Admin, R::Member, R::Bookkeeper, R::ReadOnly] {
        assert!(
            tools_for(role).iter().any(|spec| spec.name == NAME),
            "{role:?}"
        );
    }
}
