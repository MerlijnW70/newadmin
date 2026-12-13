#![cfg(test)]

use ai::{LineCheck, PriceCheck, PriceStatus, PriceTotals, price_check};
use commands::execute;
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppError, MembershipRole as R, TenantId, UserId};
use proposals::model::Origin;
use proposals::{CreateProposal, ProposalStepInput};
use serde_json::{Value, json};
use uuid::Uuid;

struct World {
    test_db: TestDb,
    org: TenantId,
    other: TenantId,
    user: UserId,
    client: Uuid,
    invoice: Uuid,
    sent: Uuid,
}

async fn one(db: &Db, sql: &str) -> Uuid {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

async fn document(
    db: &Db,
    org: Uuid,
    client: Uuid,
    head: (&str, &str, &str, &str),
    lines: &[(&str, &str, &str)],
) -> Uuid {
    let (kind, status, number, date) = head;
    let sql = format!(
        "INSERT INTO documents (organization_id, kind, client_id, locale) \
         VALUES ('{org}', '{kind}', '{client}', 'nl') RETURNING id"
    );
    let id = one(db, &sql).await;
    for (position, (description, unit, price)) in lines.iter().enumerate() {
        let sql = format!(
            "INSERT INTO document_lines (organization_id, document_id, position, description, \
             quantity, unit, unit_price, vat_category, vat_basis_points) VALUES ('{org}', '{id}', \
             {}, '{description}', 1, '{unit}', {price}, 'S', 2100)",
            position + 1
        );
        sqlx::query(&sql).execute(db.pool()).await.unwrap();
    }
    let mut conn = db.pool().acquire().await.unwrap();
    let frozen = documents::freeze(&mut conn, id).await.unwrap();
    let sql = format!(
        "UPDATE documents SET status = '{status}', number = '{number}', issue_date = DATE '{date}', \
         seller = '{{}}'::jsonb, buyer = '{{}}'::jsonb, frozen_totals = $1 WHERE id = '{id}'"
    );
    let query = sqlx::query(&sql).bind(frozen);
    query.execute(&mut *conn).await.unwrap();
    id
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let db = test_db.db();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Alpha', 'alpha') RETURNING id";
        let org = one(db, sql).await;
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Beta', 'beta') RETURNING id";
        let other = one(db, sql).await;
        let sql = "INSERT INTO users (email, display_name) VALUES ('check@example.com', 'C') \
                   RETURNING id";
        let user = UserId::from_uuid(one(db, sql).await);
        let sql = format!(
            "INSERT INTO clients (organization_id, kind, name) \
             VALUES ('{org}', 'company', 'Fictional Bakery BV') RETURNING id"
        );
        let client = one(db, &sql).await;
        let advice = [("Advies op locatie", "hour", "85.0000")];
        let head = ("invoice", "issued", "F-2026-0001", "2026-03-01");
        let invoice = document(db, org, client, head, &advice).await;
        let head = ("quote", "accepted", "O-2026-0001", "2026-01-10");
        document(
            db,
            org,
            client,
            head,
            &[("Advies op locatie", "hour", "85")],
        )
        .await;
        let head = ("quote", "sent", "O-2026-0002", "2026-02-01");
        let sent = document(
            db,
            org,
            client,
            head,
            &[("Workshop broodbakken", "piece", "450")],
        )
        .await;
        World {
            test_db,
            org: TenantId::from_uuid(org),
            other: TenantId::from_uuid(other),
            user,
            client,
            invoice,
            sent,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn propose(&self, org: TenantId, steps: Vec<(&str, Value)>) -> Uuid {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Ai,
        };
        let steps = steps
            .into_iter()
            .map(|(tool, input)| ProposalStepInput {
                tool: tool.into(),
                input,
            })
            .collect();
        let command = CreateProposal {
            summary: "Draft quote".into(),
            steps,
            rationale: None,
            origin: Origin::Chat,
            model: None,
            usage_id: None,
            untrusted: false,
        };
        execute(self.db(), actor, org, R::Owner, command)
            .await
            .unwrap()
            .id
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn line(description: &str, unit: &str, price: &str) -> Value {
    json!({
        "description": description,
        "quantity": "1",
        "unit": unit,
        "unit_price": price,
        "vat": { "category": "S", "basis_points": 2100 },
        "kind": null,
        "optional": null,
        "tiers": null,
    })
}

fn add(line: Value) -> (&'static str, Value) {
    let input = json!({
        "id": { "$step": 0, "$pointer": "/id" },
        "expected_version": { "$step": 0, "$pointer": "/version" },
        "line": line,
        "position": null,
    });
    ("documents.add_line", input)
}

fn statuses(check: &PriceCheck) -> Vec<(i32, PriceStatus)> {
    check.lines.iter().map(|l| (l.step, l.status)).collect()
}

fn create(client: Uuid) -> (&'static str, Value) {
    let header = json!({ "client_id": client, "locale": null, "discount_basis_points": null, "notes": null, "buyer_reference": null });
    (
        "documents.create",
        json!({ "kind": "quote", "header": header }),
    )
}

#[tokio::test]
async fn r4_each_proposed_line_is_sourced_missing_unsourced_or_skipped() {
    let w = World::new().await;
    let mut discount = line("Korting vaste klant", "piece", "-10");
    discount["kind"] = json!("discount");
    let update = json!({
        "id": { "$step": 0, "$pointer": "/id" },
        "line_id": { "$step": 1, "$pointer": "/lines/0/id" },
        "expected_version": { "$step": 2, "$pointer": "/version" },
        "line": line("advies LOCATIE", "hour", "85.0000"),
    });
    let steps = vec![
        create(w.client),
        add(line("Advies op locatie", "hour", "85")),
        add(line("Advies op locatie", "hour", "85.0")),
        ("documents.update_line", update),
        add(line("Ontwerp logo", "hour", "0.00")),
        add(line("Advies op locatie", "day", "85")),
        add(line("Advies op locatie", "hour", "86")),
        add(discount),
        (
            "documents.remove_line",
            json!({ "id": { "$step": 0, "$pointer": "/id" }, "line_id": Uuid::from_u128(3), "expected_version": 1 }),
        ),
    ];
    let id = w.propose(w.org, steps).await;
    let check = price_check(w.db(), w.org, id).await.unwrap();
    assert_eq!(check.proposal_id, id);
    let expected = vec![
        (1, PriceStatus::Sourced),
        (2, PriceStatus::Sourced),
        (3, PriceStatus::Sourced),
        (4, PriceStatus::Missing),
        (5, PriceStatus::Unsourced),
        (6, PriceStatus::Unsourced),
        (7, PriceStatus::Skipped),
    ];
    assert_eq!(statuses(&check), expected);
    let totals = PriceTotals {
        lines: 7,
        sourced: 3,
        missing: 1,
        unsourced: 2,
    };
    assert_eq!(check.totals, totals);
    for sourced in &check.lines[..3] {
        let source = sourced.source.as_ref().unwrap();
        assert_eq!(source.document_id, w.invoice);
        assert_eq!(source.document_number, "F-2026-0001");
        assert_eq!(source.unit_price, "85");
    }
    assert!(check.lines[3..].iter().all(|l| l.source.is_none()));
    assert!(check.lines.iter().all(|l| l.tiers_checked.is_none()));
    let first = LineCheck {
        step: 1,
        description: "Advies op locatie".into(),
        unit: "hour".into(),
        unit_price: "85".into(),
        status: PriceStatus::Sourced,
        source: check.lines[0].source.clone(),
        tiers_checked: None,
    };
    assert_eq!(check.lines[0], first);
    assert_eq!(check.lines[3].unit_price, "0.00");
    assert_eq!(check.lines[6].description, "Korting vaste klant");
    w.drop().await;
}

#[tokio::test]
async fn r4_a_line_with_tiers_reports_tiers_checked_false() {
    let w = World::new().await;
    let mut tiered = line("Workshop broodbakken", "piece", "450.00");
    tiered["tiers"] = json!([{ "from_quantity": "10", "unit_price": "400" }]);
    let mut empty = line("Workshop broodbakken", "piece", "451");
    empty["tiers"] = json!([]);
    let mut zero = line("Workshop extra", "piece", "0");
    zero["tiers"] = json!([{ "from_quantity": "5", "unit_price": "10" }]);
    let steps = vec![create(w.client), add(tiered), add(empty), add(zero)];
    let id = w.propose(w.org, steps).await;
    let check = price_check(w.db(), w.org, id).await.unwrap();
    let found: Vec<(PriceStatus, Option<bool>)> = check
        .lines
        .iter()
        .map(|l| (l.status, l.tiers_checked))
        .collect();
    assert_eq!(
        found,
        [
            (PriceStatus::Sourced, Some(false)),
            (PriceStatus::Unsourced, None),
            (PriceStatus::Missing, Some(false)),
        ]
    );
    assert_eq!(check.lines[0].source.as_ref().unwrap().document_id, w.sent);
    let json = serde_json::to_value(&check).unwrap();
    assert_eq!(json["lines"][0]["tiers_checked"], json!(false));
    assert_eq!(json["lines"][0]["status"], json!("sourced"));
    assert!(json["lines"][1].get("tiers_checked").is_none());
    assert!(json["lines"][1].get("source").is_none());
    assert_eq!(json["lines"][2]["status"], json!("missing"));
    assert_eq!(
        json["totals"],
        json!({ "lines": 3, "sourced": 1, "missing": 1, "unsourced": 1 })
    );
    w.drop().await;
}

#[tokio::test]
async fn r4_unparsable_lines_are_unsourced_and_steps_without_a_line_are_left_out() {
    let w = World::new().await;
    let steps = vec![
        create(w.client),
        add(line("Advies op locatie", "bucket", "85")),
        add(line("Advies op locatie", "hour", "lots")),
        add(json!("not a line")),
        ("documents.update_line", json!({ "id": Uuid::from_u128(4) })),
    ];
    let id = w.propose(w.org, steps).await;
    let check = price_check(w.db(), w.org, id).await.unwrap();
    let expected = vec![(1, PriceStatus::Unsourced), (2, PriceStatus::Unsourced)];
    assert_eq!(statuses(&check), expected);
    assert_eq!(check.totals.lines, 2);
    assert_eq!(check.totals.unsourced, 2);
    w.drop().await;
}

#[tokio::test]
async fn r4_another_tenants_or_an_unknown_proposal_is_not_found() {
    let w = World::new().await;
    let foreign = w.propose(w.other, vec![create(w.client)]).await;
    assert_eq!(
        price_check(w.db(), w.org, foreign).await,
        Err(AppError::NotFound)
    );
    let unknown = Uuid::from_u128(99);
    assert_eq!(
        price_check(w.db(), w.org, unknown).await,
        Err(AppError::NotFound)
    );
    let own = price_check(w.db(), w.other, foreign).await.unwrap();
    assert_eq!(own.lines, vec![]);
    assert_eq!(own.totals, PriceTotals::default());
    w.drop().await;
}

#[tokio::test]
async fn e2_e3_equal_numbers_and_step_references_do_not_change_the_check() {
    let w = World::new().await;
    let mut steps = vec![create(w.client)];
    for price in ["85", "85.0", "85.0000"] {
        steps.push(add(line("Advies op locatie", "hour", price)));
    }
    let id = w.propose(w.org, steps).await;
    let check = price_check(w.db(), w.org, id).await.unwrap();
    assert_eq!(check.totals.sourced, 3);
    let prices: Vec<&str> = check.lines.iter().map(|l| l.unit_price.as_str()).collect();
    assert_eq!(prices, ["85", "85.0", "85.0000"]);
    w.drop().await;
}
