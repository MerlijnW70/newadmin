#![cfg(test)]

use std::time::Duration;

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{AddLine, CreateDocument, Document, HeaderInput, LineInput, LineVat};
use importer::{CommitImport, ImportBatch, ImportSource};
use invoicing::IssueInvoice;
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, TenantId, UserId};
use numbering::{Kind, lock_series};
use org::{ProfileAddressInput, ProfileInput, UpdateProfile, get_profile};
use serde_json::json;
use sqlx::PgPool;
use sqlx::types::Uuid;

fn s(value: &str) -> Option<String> {
    Some(value.to_string())
}

fn profile() -> ProfileInput {
    ProfileInput {
        legal_name: s("Seller Test BV"),
        address: ProfileAddressInput {
            street: s("Teststraat 1"),
            postal_code: s("1234 AB"),
            city: s("Teststad"),
            country_code: s("NL"),
        },
        vat_number: s("NL123456789B01"),
        coc_number: s("12345678"),
        iban: s("BE68539007547034"),
        ..ProfileInput::default()
    }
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
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@example.com', 'U') \
                   RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name, payment_term_days) \
                   VALUES ($1, 'company', 'Buyer Test BV', 14) RETURNING id";
        let client = sqlx::query_scalar(sql).bind(org).fetch_one(pool).await;
        let world = World {
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
            client: client.unwrap(),
            test_db,
        };
        let version = get_profile(world.db(), world.org).await.unwrap().version;
        let update = UpdateProfile {
            expected_version: version,
            profile: profile(),
        };
        world.run(update).await.unwrap();
        let sql = "INSERT INTO import_refs (organization_id, source, record_kind, external_id, \
                   target_id) VALUES ($1, 'manual', 'client', 'known', $2)";
        let query = sqlx::query(sql).bind(org).bind(world.client);
        query.execute(world.db().pool()).await.unwrap();
        world
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    fn actor(&self) -> Actor {
        Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        }
    }

    async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        execute(self.db(), self.actor(), self.org, R::Owner, cmd).await
    }

    async fn draft(&self) -> Document {
        let header = HeaderInput {
            client_id: self.client,
            locale: None,
            discount_basis_points: None,
            notes: None,
            buyer_reference: None,
        };
        let create = CreateDocument {
            kind: "invoice".into(),
            header,
        };
        let document = self.run(create).await.unwrap();
        let line = LineInput {
            description: "Work".into(),
            quantity: "1".into(),
            unit: "piece".into(),
            unit_price: "100.00".into(),
            vat: LineVat {
                category: "S".into(),
                basis_points: 2100,
            },
            kind: None,
            optional: None,
            tiers: None,
        };
        let add = AddLine {
            id: document.id,
            expected_version: document.version,
            line,
            position: None,
        };
        self.run(add).await.unwrap()
    }
}

async fn waiting(pool: &PgPool) -> i64 {
    let sql = "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND NOT granted \
               AND database = (SELECT oid FROM pg_database WHERE datname = current_database())";
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

async fn until_waiting(pool: &PgPool, count: i64) {
    for _ in 0..500 {
        if waiting(pool).await == count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(waiting(pool).await, count);
}

fn batch() -> ImportBatch {
    let document = json!({
        "external_id": "d1", "kind": "credit_note", "number": "F-2026-0050",
        "client_external_id": "known", "issue_date": "2026-12-11",
        "lines": [{ "description": "Work", "quantity": "-1", "unit_price": "100.00",
                    "vat": { "category": "S", "basis_points": 2100 } }],
    });
    serde_json::from_value(json!({ "clients": [], "documents": [document] })).unwrap()
}

#[tokio::test]
async fn an_issue_waits_for_an_import_of_the_same_series() {
    let w = World::new().await;
    let draft = w.draft().await;
    let pool = w.db().pool();
    let mut holder = w.db().tenant_tx(w.org).await.unwrap();
    lock_series(holder.conn(), w.org, Kind::Invoice)
        .await
        .unwrap();
    let (db, org, actor) = (w.db().clone(), w.org, w.actor());
    let commit = CommitImport {
        source: ImportSource::Manual,
        batch: batch(),
    };
    let import = tokio::spawn(async move { execute(&db, actor, org, R::Owner, commit).await });
    until_waiting(pool, 1).await;
    let (db, org, actor) = (w.db().clone(), w.org, w.actor());
    let issue = IssueInvoice {
        id: draft.id,
        expected_version: draft.version,
        issue_date: s("2026-11-01"),
    };
    let issue = tokio::spawn(async move { execute(&db, actor, org, R::Owner, issue).await });
    until_waiting(pool, 2).await;
    holder.commit().await.unwrap();
    let imported = import.await.unwrap().unwrap();
    assert_eq!(imported.report.counts.documents.create, 1);
    let refused = issue.await.unwrap().unwrap_err();
    assert_eq!(refused.code(), "date_before_last_issued");
    let draft = documents::get_document(w.db(), w.org, draft.id)
        .await
        .unwrap();
    let issue = IssueInvoice {
        id: draft.id,
        expected_version: draft.version,
        issue_date: s("2026-12-11"),
    };
    let issued = w.run(issue).await.unwrap();
    assert_eq!(issued.number.as_deref(), Some("F-2026-0001"));
    w.test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn an_imported_credit_note_cannot_take_an_invoice_number() {
    let w = World::new().await;
    let draft = w.draft().await;
    let issue = IssueInvoice {
        id: draft.id,
        expected_version: draft.version,
        issue_date: s("2026-12-01"),
    };
    w.run(issue).await.unwrap();
    let mut taken = batch();
    taken.documents[0].number = "F-2026-0001".into();
    let report = importer::dry_run(w.db(), w.org, ImportSource::Manual, &taken).await;
    let found: Vec<_> = report
        .unwrap()
        .errors
        .into_iter()
        .map(|e| (e.field, e.code))
        .collect();
    assert_eq!(found, [("number".to_string(), "number_taken".to_string())]);
    let report = importer::dry_run(w.db(), w.org, ImportSource::Manual, &batch()).await;
    assert!(report.unwrap().errors.is_empty());
    w.test_db.drop_db().await.unwrap();
}
