#![cfg(test)]

use commands::execute;
use db::TestDb;
use documents::codes::CREDIT_NOTE_CLIENT;
use documents::header::credit_note_client;
use documents::{CreateDocument, Document, HeaderInput, UpdateHeader};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId, UserId};
use sqlx::types::Uuid;

struct World {
    test_db: TestDb,
    org: TenantId,
    user: UserId,
}

fn header(client_id: Uuid, notes: Option<&str>) -> HeaderInput {
    HeaderInput {
        client_id,
        locale: None,
        discount_basis_points: None,
        notes: notes.map(String::from),
        buyer_reference: None,
        subject: None,
        intro: None,
    }
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('alpha', 'alpha') RETURNING id";
        let org = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@example.com', 'U') \
                   RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        World {
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
            test_db,
        }
    }

    async fn client(&self, name: &str) -> Uuid {
        let sql = "INSERT INTO clients (organization_id, kind, name) \
                   VALUES ($1, 'company', $2) RETURNING id";
        let query = sqlx::query_scalar(sql).bind(self.org.as_uuid()).bind(name);
        query.fetch_one(self.test_db.db().pool()).await.unwrap()
    }

    async fn run<C: commands::Command>(&self, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.test_db.db(), actor, self.org, R::Owner, cmd).await
    }

    async fn insert_credit(&self, invoice: Uuid, client: Uuid) -> Result<Uuid, sqlx::Error> {
        let sql = "INSERT INTO documents (organization_id, kind, client_id, locale, relation, \
                   related_document_id) VALUES ($1, 'credit_note', $2, 'nl', 'credits', $3) \
                   RETURNING id";
        let query = sqlx::query_scalar(sql)
            .bind(self.org.as_uuid())
            .bind(client);
        query
            .bind(invoice)
            .fetch_one(self.test_db.db().pool())
            .await
    }

    async fn document(&self, id: Uuid) -> Document {
        documents::get_document(self.test_db.db(), self.org, id)
            .await
            .unwrap()
    }
}

fn update(document: &Document, header: HeaderInput) -> UpdateHeader {
    UpdateHeader {
        id: document.id,
        expected_version: document.version,
        header,
    }
}

#[tokio::test]
async fn e6_a_credit_note_keeps_the_client_of_its_invoice() {
    let w = World::new().await;
    let buyer = w.client("Buyer BV").await;
    let other = w.client("Other BV").await;
    let create = CreateDocument {
        kind: "invoice".into(),
        header: header(buyer, None),
    };
    let invoice = w.run(create).await.unwrap();
    let foreign = w.insert_credit(invoice.id, other).await.unwrap_err();
    assert!(
        foreign
            .to_string()
            .contains("must keep the client of its invoice"),
        "{foreign}"
    );
    let note = w.insert_credit(invoice.id, buyer).await.unwrap();
    let note = w.document(note).await;
    let moved = w.run(update(&note, header(other, None))).await;
    assert_eq!(moved, Err(credit_note_client()));
    let AppError::Validation { fields } = credit_note_client() else {
        panic!()
    };
    assert_eq!(fields[0].field, "client_id");
    assert_eq!(fields[0].code, CREDIT_NOTE_CLIENT);
    assert_eq!(CREDIT_NOTE_CLIENT.as_str(), "credit_note_client");
    assert_eq!(w.document(note.id).await.version, note.version);
    let kept = w.run(update(&note, header(buyer, Some("Order 7")))).await;
    let kept = kept.unwrap();
    assert_eq!(
        (kept.client_id, kept.notes.as_deref()),
        (buyer, Some("Order 7"))
    );
    let sql = "UPDATE documents SET client_id = $2 WHERE id = $1";
    let query = sqlx::query(sql).bind(note.id).bind(other);
    let refused = query.execute(w.test_db.db().pool()).await.unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("must keep the client of its invoice"),
        "{refused}"
    );
    let free = w.run(update(&invoice, header(other, None))).await.unwrap();
    assert_eq!(free.client_id, other);
    w.test_db.drop_db().await.unwrap();
}
