#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{AddLine, CreateDocument, Document, DocumentTotals, HeaderInput, LineInput};
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, TenantId, UserId};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::types::Uuid;

const EXAMPLES: &str = include_str!("../../../../contract/examples/line-amounts.json");

#[derive(Debug, Deserialize)]
struct Examples {
    cases: Vec<Case>,
}

#[derive(Debug, Deserialize)]
struct Case {
    name: String,
    kind: String,
    discount_basis_points: Option<u32>,
    lines: Vec<LineInput>,
    expected: Expected,
}

#[derive(Debug, Deserialize)]
struct Expected {
    lines: Vec<Value>,
    totals: DocumentTotals,
    optional_lines_net: String,
}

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
                   VALUES ('user@example.com', 'U') RETURNING id";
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

    async fn document(&self, case: &Case) -> Document {
        let header = HeaderInput {
            client_id: self.client,
            locale: None,
            discount_basis_points: case.discount_basis_points,
            notes: None,
            buyer_reference: None,
            subject: None,
            intro: None,
        };
        let kind = case.kind.clone();
        let mut document = self.run(CreateDocument { kind, header }).await.unwrap();
        for line in &case.lines {
            let add = AddLine {
                id: document.id,
                expected_version: document.version,
                line: line.clone(),
                position: None,
            };
            document = self.run(add).await.unwrap();
        }
        document
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn line_amounts(document: &Document) -> Vec<Value> {
    let amounts = |line: &documents::DocumentLine| {
        json!({
            "net": line.net,
            "effective_unit_price": line.effective_unit_price,
            "next_tier": line.next_tier,
        })
    };
    document.lines.iter().map(amounts).collect()
}

fn examples() -> Examples {
    serde_json::from_str(EXAMPLES).unwrap()
}

#[test]
fn the_examples_cover_every_required_kind_of_case() {
    let cases = examples().cases;
    assert!(cases.len() >= 20);
    let lines: Vec<&LineInput> = cases.iter().flat_map(|case| &case.lines).collect();
    let has = |test: &dyn Fn(&LineInput) -> bool| lines.iter().any(|line| test(line));
    let package = |line: &LineInput| line.tier_mode == Some(documents::TierMode::Package);
    let tiered =
        |line: &LineInput| !package(line) && line.tiers.as_ref().is_some_and(|t| !t.is_empty());
    assert!(has(&package));
    assert!(has(&tiered));
    assert!(has(&|line| line.kind.as_deref() == Some("discount")));
    assert!(has(&|line| line.optional == Some(true)));
    assert!(has(&|line| line.vat.basis_points == 900));
    assert!(
        cases
            .iter()
            .any(|case| case.discount_basis_points.unwrap_or(0) > 0)
    );
    for case in &cases {
        assert_eq!(case.expected.lines.len(), case.lines.len(), "{}", case.name);
    }
}

#[tokio::test]
async fn every_example_matches_the_server_calculation() {
    let world = World::new().await;
    for case in examples().cases {
        let document = world.document(&case).await;
        assert_eq!(
            line_amounts(&document),
            case.expected.lines,
            "{}",
            case.name
        );
        assert_eq!(document.totals, case.expected.totals, "{}", case.name);
        let optional = &document.optional_lines_net;
        assert_eq!(optional, &case.expected.optional_lines_net, "{}", case.name);
    }
    world.drop().await;
}
