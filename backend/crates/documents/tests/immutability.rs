#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{
    AddLine, CreateDocument, Document, HeaderInput, LineInput, LineVat, RemoveLine, TierInput,
    UpdateHeader, UpdateLine, get_document,
};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId, UserId};
use sqlx::types::Uuid;

const IMMUTABLE: &str = "P0001";

struct World {
    test_db: TestDb,
    org: TenantId,
    user: UserId,
    client: Uuid,
}

type Refusal = Result<(), (String, String)>;
type State = (String, i32, Option<String>, i64, Option<String>);

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('alpha', 'alpha') RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@x.test', 'U') RETURNING id";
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

    async fn sql(&self, sql: &str, id: Uuid) -> Refusal {
        let mut tx = self.db().tenant_tx(self.org).await.unwrap();
        let done = sqlx::query(sql).bind(id).execute(tx.conn()).await;
        match done {
            Ok(_) => {
                tx.commit().await.unwrap();
                Ok(())
            }
            Err(error) => {
                let found = error.as_database_error().unwrap();
                let code = found.code().unwrap_or_default().to_string();
                Err((code, found.message().to_string()))
            }
        }
    }

    async fn draft(&self, kind: &str) -> Document {
        let header = HeaderInput {
            client_id: self.client,
            locale: None,
            discount_basis_points: None,
            notes: None,
            buyer_reference: None,
        };
        let kind = kind.into();
        let created = self.run(CreateDocument { kind, header }).await.unwrap();
        let add = AddLine {
            id: created.id,
            expected_version: created.version,
            line: line("Fictional work"),
            position: None,
        };
        self.run(add).await.unwrap()
    }

    async fn finalized(&self, kind: &str, status: &str) -> Document {
        let draft = self.draft(kind).await;
        let sql = format!(
            "UPDATE documents SET status = '{status}', number = 'N-' || left(id::text, 8), \
             issue_date = DATE '2026-03-01', seller = '{{}}'::jsonb, buyer = '{{}}'::jsonb \
             WHERE id = $1"
        );
        assert_eq!(self.sql(&sql, draft.id).await, Ok(()));
        draft
    }

    async fn owner_sql(&self, sql: &str, id: Uuid) -> Refusal {
        let done = sqlx::query(sql).bind(id).execute(self.db().pool()).await;
        done.map(|_| ()).map_err(|error| {
            let found = error.as_database_error().unwrap();
            let code = found.code().unwrap_or_default().to_string();
            (code, found.message().to_string())
        })
    }

    async fn state(&self, id: Uuid) -> State {
        let sql = "SELECT status, version, notes,                    (SELECT count(*) FROM document_lines WHERE document_id = $1),                    (SELECT string_agg(description, ',') FROM document_lines WHERE document_id = $1)                    FROM documents WHERE id = $1";
        let query = sqlx::query_as(sql).bind(id);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn payment(&self, document: Uuid) -> Uuid {
        let mut tx = self.db().tenant_tx(self.org).await.unwrap();
        let sql = "INSERT INTO payments (organization_id, document_id, amount, paid_on, method, \
                   created_by) VALUES ($1, $2, 10.00, DATE '2026-03-02', 'bank_transfer', $3) \
                   RETURNING id";
        let id = sqlx::query_scalar(sql)
            .bind(self.org.as_uuid())
            .bind(document)
            .bind(self.user.as_uuid())
            .fetch_one(tx.conn())
            .await
            .unwrap();
        tx.commit().await.unwrap();
        id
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
        tiers: Some(vec![TierInput {
            from_quantity: "10".into(),
            unit_price: "9.00".into(),
        }]),
    }
}

fn refused(result: Refusal) {
    let (code, message) = result.unwrap_err();
    assert_eq!(code, IMMUTABLE);
    assert!(message.starts_with("immutable:"), "{message}");
}

const INSERT_LINE: &str = "INSERT INTO document_lines (organization_id, document_id, position, \
     description, quantity, unit, unit_price, vat_category, vat_basis_points) \
     SELECT organization_id, id, 9, 'Extra', 1, 'piece', 1, 'S', 2100 FROM documents WHERE id = $1";
const UPDATE_LINES: &str = "UPDATE document_lines SET description = 'Changed' \
     WHERE document_id = $1";
const DELETE_LINES: &str = "DELETE FROM document_lines WHERE document_id = $1";
const INSERT_TIER: &str = "INSERT INTO document_line_tiers (line_id, organization_id, \
     from_quantity, unit_price) SELECT id, organization_id, 20, 8 FROM document_lines \
     WHERE document_id = $1";
const UPDATE_TIERS: &str = "UPDATE document_line_tiers SET unit_price = 1 WHERE line_id IN \
     (SELECT id FROM document_lines WHERE document_id = $1)";
const DELETE_TIERS: &str = "DELETE FROM document_line_tiers WHERE line_id IN \
     (SELECT id FROM document_lines WHERE document_id = $1)";

#[tokio::test]
async fn e1_an_issued_invoice_its_lines_and_tiers_are_immutable() {
    let w = World::new().await;
    let issued = w.finalized("invoice", "issued").await;
    refused(
        w.sql("UPDATE documents SET notes = 'x' WHERE id = $1", issued.id)
            .await,
    );
    refused(
        w.owner_sql("DELETE FROM documents WHERE id = $1", issued.id)
            .await,
    );
    refused(
        w.sql(
            "UPDATE documents SET status = 'draft' WHERE id = $1",
            issued.id,
        )
        .await,
    );
    for sql in [INSERT_LINE, UPDATE_LINES, DELETE_LINES] {
        refused(w.sql(sql, issued.id).await);
    }
    for sql in [INSERT_TIER, DELETE_TIERS] {
        refused(w.sql(sql, issued.id).await);
    }
    refused(w.owner_sql(UPDATE_TIERS, issued.id).await);
    let bump = "UPDATE documents SET version = version + 1, updated_at = now() WHERE id = $1";
    assert_eq!(w.sql(bump, issued.id).await, Ok(()));
    let after = w.state(issued.id).await;
    let version = issued.version + 1;
    let kept = Some("Fictional work".to_string());
    assert_eq!(after, ("issued".into(), version, None, 1, kept));
    let update = UpdateHeader {
        id: issued.id,
        expected_version: version,
        header: HeaderInput {
            client_id: w.client,
            locale: None,
            discount_basis_points: None,
            notes: Some("x".into()),
            buyer_reference: None,
        },
    };
    assert_eq!(w.run(update).await.unwrap_err().code(), "not_editable");
    let add = AddLine {
        id: issued.id,
        expected_version: version,
        line: line("Late"),
        position: None,
    };
    assert_eq!(w.run(add).await.unwrap_err().code(), "not_editable");
    w.drop().await;
}

#[tokio::test]
async fn e1_lines_moved_between_documents_are_guarded_on_both_sides() {
    let w = World::new().await;
    let issued = w.finalized("invoice", "issued").await;
    let draft = w.draft("invoice").await;
    let into_issued = format!(
        "UPDATE document_lines SET document_id = '{}' WHERE document_id = $1",
        issued.id
    );
    refused(w.sql(&into_issued, draft.id).await);
    let out_of_issued = format!(
        "UPDATE document_lines SET document_id = '{}' WHERE document_id = $1",
        draft.id
    );
    refused(w.sql(&out_of_issued, issued.id).await);
    let tier_into_issued = format!(
        "UPDATE document_line_tiers SET line_id = '{}' WHERE line_id IN \
         (SELECT id FROM document_lines WHERE document_id = $1)",
        issued.lines[0].id
    );
    refused(w.owner_sql(&tier_into_issued, draft.id).await);
    let tier_out_of_issued = format!(
        "UPDATE document_line_tiers SET line_id = '{}' WHERE line_id IN \
         (SELECT id FROM document_lines WHERE document_id = $1)",
        draft.lines[0].id
    );
    refused(w.owner_sql(&tier_out_of_issued, issued.id).await);
    w.drop().await;
}

#[tokio::test]
async fn e2_a_sent_quote_may_only_be_accepted_or_declined() {
    let w = World::new().await;
    let sent = w.finalized("quote", "sent").await;
    refused(
        w.sql("UPDATE documents SET notes = 'x' WHERE id = $1", sent.id)
            .await,
    );
    refused(
        w.sql(
            "UPDATE documents SET status = 'draft' WHERE id = $1",
            sent.id,
        )
        .await,
    );
    let accept = "UPDATE documents SET status = 'accepted', version = version + 1, \
                  updated_at = now() WHERE id = $1";
    assert_eq!(w.sql(accept, sent.id).await, Ok(()));
    assert_eq!(w.state(sent.id).await.0, "accepted");
    let decline = "UPDATE documents SET status = 'declined' WHERE id = $1";
    refused(w.sql(decline, sent.id).await);
    refused(
        w.sql(
            "UPDATE documents SET status = 'sent' WHERE id = $1",
            sent.id,
        )
        .await,
    );
    let other = w.finalized("quote", "sent").await;
    assert_eq!(w.sql(decline, other.id).await, Ok(()));
    let accept_declined = "UPDATE documents SET status = 'accepted' WHERE id = $1";
    refused(w.sql(accept_declined, other.id).await);
    refused(w.sql(INSERT_LINE, other.id).await);
    w.drop().await;
}

#[tokio::test]
async fn e3_payments_can_only_be_voided_once() {
    let w = World::new().await;
    let issued = w.finalized("invoice", "issued").await;
    let payment = w.payment(issued.id).await;
    refused(
        w.sql("UPDATE payments SET amount = 20 WHERE id = $1", payment)
            .await,
    );
    refused(
        w.sql("UPDATE payments SET note = 'x' WHERE id = $1", payment)
            .await,
    );
    refused(
        w.owner_sql("DELETE FROM payments WHERE id = $1", payment)
            .await,
    );
    let void = format!(
        "UPDATE payments SET voided_at = now(), voided_by = '{}', void_reason = 'Typo' \
         WHERE id = $1",
        w.user.as_uuid()
    );
    assert_eq!(w.sql(&void, payment).await, Ok(()));
    let reason = "UPDATE payments SET void_reason = 'Other' WHERE id = $1";
    refused(w.sql(reason, payment).await);
    refused(w.sql(&void, payment).await);
    refused(
        w.owner_sql("DELETE FROM payments WHERE id = $1", payment)
            .await,
    );
    let unvoid = "UPDATE payments SET voided_at = NULL, voided_by = NULL, void_reason = NULL \
                  WHERE id = $1";
    refused(w.sql(unvoid, payment).await);
    w.drop().await;
}

#[tokio::test]
async fn e4_drafts_stay_free_through_the_commands_and_sql() {
    let w = World::new().await;
    let draft = w.draft("invoice").await;
    let update = UpdateHeader {
        id: draft.id,
        expected_version: draft.version,
        header: HeaderInput {
            client_id: w.client,
            locale: None,
            discount_basis_points: Some(100),
            notes: Some("Changed".into()),
            buyer_reference: None,
        },
    };
    let draft = w.run(update).await.unwrap();
    assert_eq!(draft.notes.as_deref(), Some("Changed"));
    let changed = UpdateLine {
        id: draft.id,
        expected_version: draft.version,
        line_id: draft.lines[0].id,
        line: line("Reworded"),
    };
    let draft = w.run(changed).await.unwrap();
    assert_eq!(draft.lines[0].description, "Reworded");
    let removed = RemoveLine {
        id: draft.id,
        expected_version: draft.version,
        line_id: draft.lines[0].id,
    };
    assert_eq!(w.run(removed).await.unwrap().lines, []);
    let other = w.draft("quote").await;
    assert_eq!(w.owner_sql(UPDATE_TIERS, other.id).await, Ok(()));
    let tiers = "SELECT count(*) FROM document_line_tiers t JOIN document_lines l \
                 ON l.id = t.line_id WHERE l.document_id = $1";
    let count = || {
        let query = sqlx::query_scalar::<_, i64>(tiers).bind(other.id);
        query.fetch_one(w.db().pool())
    };
    assert_eq!(w.sql(INSERT_TIER, other.id).await, Ok(()));
    assert_eq!(count().await.unwrap(), 2);
    assert_eq!(w.sql(DELETE_TIERS, other.id).await, Ok(()));
    assert_eq!(count().await.unwrap(), 0);
    for sql in [INSERT_LINE, UPDATE_LINES, DELETE_LINES] {
        assert_eq!(w.sql(sql, other.id).await, Ok(()));
    }
    assert_eq!(w.state(other.id).await.3, 0);
    let delete = "DELETE FROM documents WHERE id = $1";
    assert_eq!(w.owner_sql(delete, other.id).await, Ok(()));
    let gone = get_document(w.db(), w.org, other.id).await;
    assert_eq!(gone.unwrap_err(), AppError::NotFound);
    w.drop().await;
}

const INSERT_DOCUMENT: &str = "INSERT INTO documents (organization_id, kind, status, client_id, \
     locale, number, issue_date, seller, buyer) SELECT organization_id, 'invoice', $2, id, 'nl', \
     $3, DATE '2026-01-05', '{}', '{}' FROM clients WHERE id = $1 RETURNING id";

async fn fresh(conn: &mut sqlx::PgConnection, client: Uuid, status: &str, number: &str) -> Uuid {
    let query = sqlx::query_scalar(INSERT_DOCUMENT)
        .bind(client)
        .bind(status)
        .bind(number);
    query.fetch_one(conn).await.unwrap()
}

async fn code_of(conn: &mut sqlx::PgConnection, sql: &str, id: Uuid) -> Option<String> {
    let done = sqlx::query(sql).bind(id).execute(conn).await;
    done.err().and_then(|error| {
        error
            .as_database_error()
            .and_then(|e| e.code())
            .map(String::from)
    })
}

#[tokio::test]
async fn r2_only_an_import_may_add_lines_to_its_own_new_imported_document() {
    let w = World::new().await;
    let mut tx = w.db().tenant_tx(w.org).await.unwrap();
    let imported = fresh(tx.conn(), w.client, "imported", "IMP-1").await;
    assert_eq!(code_of(tx.conn(), INSERT_LINE, imported).await, None);
    assert_eq!(code_of(tx.conn(), INSERT_TIER, imported).await, None);
    tx.commit().await.unwrap();
    for sql in [
        INSERT_LINE,
        INSERT_TIER,
        UPDATE_LINES,
        DELETE_TIERS,
        DELETE_LINES,
    ] {
        refused(w.sql(sql, imported).await);
    }
    refused(w.owner_sql(UPDATE_TIERS, imported).await);
    let immutable = Some(IMMUTABLE.to_string());
    let cases = [
        (
            "imported",
            "IMP-2",
            Some("UPDATE documents SET version = 2 WHERE id = $1"),
        ),
        ("issued", "F-1", None),
    ];
    for (status, number, before) in cases {
        let mut tx = w.db().tenant_tx(w.org).await.unwrap();
        let id = fresh(tx.conn(), w.client, status, number).await;
        if let Some(sql) = before {
            assert_eq!(code_of(tx.conn(), sql, id).await, None);
        }
        assert_eq!(
            code_of(tx.conn(), INSERT_LINE, id).await,
            immutable,
            "{number}"
        );
    }
    for sql in [UPDATE_LINES, DELETE_LINES, DELETE_TIERS] {
        let mut tx = w.db().tenant_tx(w.org).await.unwrap();
        let id = fresh(tx.conn(), w.client, "imported", "IMP-3").await;
        assert_eq!(code_of(tx.conn(), INSERT_LINE, id).await, None);
        assert_eq!(code_of(tx.conn(), INSERT_TIER, id).await, None);
        assert_eq!(code_of(tx.conn(), sql, id).await, immutable, "{sql}");
    }
    w.drop().await;
}
