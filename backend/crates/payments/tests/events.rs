#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppResult, MembershipRole, TenantId, UserId};
use payments::{RecordPayment, VoidPayment};
use serde_json::{Value, json};
use sqlx::types::Uuid;

const NOTE: &str = "Paid by Fictional Buyer, buyer@example.com";

type EventRow = (String, Option<String>, Option<Uuid>, Value, String);

struct World {
    test_db: TestDb,
    org: TenantId,
    user: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('alpha', 'alpha') RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name) \
                   VALUES ($1, 'company', 'Fictional Buyer BV')";
        sqlx::query(sql).bind(org).execute(pool).await.unwrap();
        let sql = "INSERT INTO users (email, display_name) VALUES ('ann@example.com', 'Ann') \
                   RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        World {
            test_db,
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn invoice(&self) -> Uuid {
        let sql = "INSERT INTO documents (organization_id, kind, status, client_id, locale) \
                   SELECT $1, 'invoice', 'draft', id, 'nl' \
                   FROM clients WHERE organization_id = $1 RETURNING id";
        let mut tx = self.db().pool().begin().await.unwrap();
        let id: Uuid = sqlx::query_scalar(sql)
            .bind(self.org.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        let sql = "INSERT INTO document_lines (organization_id, document_id, position, \
                   description, quantity, unit, unit_price, vat_category, vat_basis_points) \
                   VALUES ($1, $2, 1, 'Fictional design', 1, 'piece', 100, 'S', 2100)";
        let query = sqlx::query(sql).bind(self.org.as_uuid()).bind(id);
        query.execute(&mut *tx).await.unwrap();
        let frozen = documents::freeze(&mut tx, id).await.unwrap();
        let sql = "UPDATE documents SET status = 'imported', number = 'F-0001', \
                   issue_date = DATE '2026-03-01', seller = '{}'::jsonb, buyer = '{}'::jsonb, \
                   frozen_totals = $2 WHERE id = $1";
        let query = sqlx::query(sql).bind(id).bind(frozen);
        query.execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        id
    }

    async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, self.org, MembershipRole::Owner, cmd).await
    }

    async fn events(&self) -> Vec<EventRow> {
        let sql = "SELECT e.topic, e.subject_type, e.subject_id, e.payload, a.command \
                   FROM outbox_events e JOIN audit_log a ON a.id = e.audit_id \
                   ORDER BY e.audit_id";
        sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn record(document_id: Uuid, amount: &str) -> RecordPayment {
    RecordPayment {
        document_id,
        amount: amount.into(),
        paid_on: "2026-01-15".into(),
        method: "bank_transfer".into(),
        reference: Some("REF-1".into()),
        note: Some(NOTE.into()),
    }
}

fn row(topic: &str, payment: Uuid, payload: Value, command: &str) -> EventRow {
    (
        topic.into(),
        Some("payment".into()),
        Some(payment),
        payload,
        command.into(),
    )
}

#[tokio::test]
async fn r3_recording_and_voiding_a_payment_emit_their_events() {
    let w = World::new().await;
    let invoice = w.invoice().await;
    let paid = w.run(record(invoice, "12.5")).await.unwrap();
    let void = VoidPayment {
        id: paid.id,
        reason: "Entered twice by Ann".into(),
    };
    w.run(void).await.unwrap();
    let rows = w.events().await;
    let expected = vec![
        row(
            "payment.recorded",
            paid.id,
            json!({ "payment_id": paid.id, "document_id": invoice, "amount_cents": 1250 }),
            "payments.record",
        ),
        row(
            "payment.voided",
            paid.id,
            json!({ "payment_id": paid.id, "document_id": invoice }),
            "payments.void",
        ),
    ];
    assert_eq!(rows, expected);
    for (_, _, _, payload, _) in &rows {
        let text = payload.to_string();
        for private in ["Fictional", "example.com", "REF-1", "Ann", "bank_transfer"] {
            assert!(!text.contains(private), "{text}");
        }
    }
    w.drop().await;
}

#[tokio::test]
async fn r3_a_refused_payment_emits_nothing() {
    let w = World::new().await;
    let invoice = w.invoice().await;
    assert!(w.run(record(invoice, "abc")).await.is_err());
    let paid = w.run(record(invoice, "0.01")).await.unwrap();
    let void = |reason: &str| VoidPayment {
        id: paid.id,
        reason: reason.into(),
    };
    w.run(void("Wrong invoice")).await.unwrap();
    assert!(w.run(void("Again")).await.is_err());
    let rows = w.events().await;
    let topics: Vec<&str> = rows.iter().map(|row| row.0.as_str()).collect();
    assert_eq!(topics, ["payment.recorded", "payment.voided"]);
    assert_eq!(rows[0].3["amount_cents"], json!(1));
    w.drop().await;
}
