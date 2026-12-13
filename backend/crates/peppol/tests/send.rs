#![cfg(test)]

use commands::{Batch, Command, execute};
use db::{Db, TestDb};
use documents::{AddLine, CreateDocument, Document, HeaderInput, LineInput, LineVat};
use invoicing::{CreditInvoice, IssueInvoice};
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, TenantId, UserId};
use org::{ProfileAddressInput, ProfileInput, UpdateProfile, get_profile};
use peppol::send::{ALREADY_SENT, RECEIVER_MISSING, SENDER_INVALID};
use peppol::{CREDIT_NOTE_DOCUMENT_TYPE, INVOICE_DOCUMENT_TYPE, SendViaPeppol, list_transmissions};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const IBAN: &str = "BE68539007547034";
const RECEIVER: &str = "iso6523-actorid-upis::0106:87654321";

fn be_vat() -> String {
    let base = 1_234_567_u64;
    format!("BE{base:08}{:02}", 97 - base % 97)
}

fn s(value: &str) -> Option<String> {
    Some(value.to_string())
}

fn profile(country: &str, coc: &str) -> ProfileInput {
    ProfileInput {
        legal_name: s("Fictional Seller BV"),
        address: ProfileAddressInput {
            street: s("Teststraat 1"),
            postal_code: s(if country == "NL" { "1234 AB" } else { "1000" }),
            city: s("Teststad"),
            country_code: s(country),
        },
        coc_number: s(coc),
        vat_number: Some(if country == "NL" {
            "NL123456789B01".into()
        } else {
            be_vat()
        }),
        iban: s(IBAN),
        ..ProfileInput::default()
    }
}

struct World {
    test_db: TestDb,
    org: TenantId,
    user: UserId,
}

impl World {
    async fn new(country: &str, coc: &str) -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('alpha', 'alpha') RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO users (email, display_name) \
                   VALUES ('owner@example.com', 'Owner') RETURNING id";
        let user: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let world = World {
            test_db,
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
        };
        let version = get_profile(world.db(), world.org).await.unwrap().version;
        let update = UpdateProfile {
            expected_version: version,
            profile: profile(country, coc),
        };
        world.run(update).await.unwrap();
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

    async fn run_as<C: Command>(&self, role: R, cmd: C) -> AppResult<C::Output> {
        execute(self.db(), self.actor(), self.org, role, cmd).await
    }

    async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        self.run_as(R::Owner, cmd).await
    }

    async fn client(&self, coc: Option<&str>, vat: Option<&str>) -> Uuid {
        let sql = "INSERT INTO clients (organization_id, kind, name, coc_number, vat_number) \
                   VALUES ($1, 'company', 'Fictional Buyer BV', $2, $3) RETURNING id";
        let query = sqlx::query_scalar(sql)
            .bind(self.org.as_uuid())
            .bind(coc)
            .bind(vat);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn draft(&self, client: Uuid, kind: &str) -> Document {
        let header = HeaderInput {
            client_id: client,
            locale: None,
            discount_basis_points: None,
            notes: None,
            buyer_reference: None,
        };
        let create = CreateDocument {
            kind: kind.into(),
            header,
        };
        let document = self.run(create).await.unwrap();
        let line = LineInput {
            description: "Fictional design".into(),
            quantity: "2".into(),
            unit: "hour".into(),
            unit_price: "50.00".into(),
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

    async fn issue(&self, document: &Document) -> Document {
        let issue = IssueInvoice {
            id: document.id,
            expected_version: document.version,
            issue_date: s("2026-03-02"),
        };
        self.run(issue).await.unwrap()
    }

    async fn issued(&self, client: Uuid) -> Document {
        self.issue(&self.draft(client, "invoice").await).await
    }

    async fn credit_note(&self, invoice: &Document) -> Document {
        let credit = CreditInvoice {
            id: invoice.id,
            expected_version: invoice.version,
        };
        let note = self.run(credit).await.unwrap();
        self.issue(&note).await
    }

    async fn scalar<T>(&self, sql: &str, id: Uuid) -> T
    where
        T: Send + Unpin + for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres>,
    {
        let query = sqlx::query_scalar(sql).bind(id);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn send(document: &Document) -> SendViaPeppol {
    SendViaPeppol {
        document_id: document.id,
    }
}

fn code<T: std::fmt::Debug>(result: AppResult<T>) -> (u16, &'static str) {
    let error = result.unwrap_err();
    (error.status_code(), error.code().as_str())
}

#[tokio::test]
async fn r5_an_issued_invoice_is_queued_with_its_exact_ubl_event_and_audit() {
    let w = World::new("NL", "12345678").await;
    let client = w.client(Some("87654321"), None).await;
    let invoice = w.issued(client).await;
    let queued = w.run(send(&invoice)).await.unwrap();
    assert_eq!(queued.document_id, invoice.id);
    assert_eq!(queued.receiver, RECEIVER);
    assert_eq!(queued.document_type, INVOICE_DOCUMENT_TYPE);
    assert_eq!(queued.status, "queued");
    assert_eq!(
        (queued.message_id.clone(), queued.error_code.clone()),
        (None, None)
    );
    assert_eq!((queued.attempts, queued.sent_at.clone()), (0, None));
    assert!(queued.created_at.ends_with('Z'), "{}", queued.created_at);
    let expected = einvoice::to_ubl(&invoice).unwrap().xml;
    let sql = "SELECT ubl FROM peppol_transmissions WHERE id = $1";
    let stored: String = w.scalar(sql, queued.id).await;
    assert_eq!(stored, expected);
    let sql = "SELECT ubl_sha256 FROM peppol_transmissions WHERE id = $1";
    let digest: Vec<u8> = w.scalar(sql, queued.id).await;
    assert_eq!(digest, Sha256::digest(expected.as_bytes()).to_vec());
    let sql = "SELECT tenant_id FROM peppol_transmissions WHERE id = $1";
    let tenant: Uuid = w.scalar(sql, queued.id).await;
    assert_eq!(tenant, w.org.as_uuid());
    let sql = "SELECT json_build_array(topic, subject_type, subject_id, payload) \
               FROM outbox_events WHERE subject_id = $1 AND topic LIKE 'peppol.%'";
    let event: Value = w.scalar(sql, invoice.id).await;
    let payload = json!({ "transmission_id": queued.id });
    assert_eq!(
        event,
        json!([
            "peppol.transmission_queued",
            "document",
            invoice.id,
            payload
        ])
    );
    let sql = "SELECT json_build_array(outcome, subject_type, subject_id, input) FROM audit_log \
               WHERE command = 'peppol.send' AND subject_id = $1";
    let audit: Value = w.scalar(sql, invoice.id).await;
    assert_eq!(audit[0], "ok");
    assert_eq!(audit[1], "document");
    assert_eq!(audit[2], json!(invoice.id));
    assert_eq!(audit[3]["input"], json!({ "document_id": invoice.id }));
    assert_eq!(audit[3]["output"]["receiver"], RECEIVER);
    assert_eq!(audit[3]["output"]["document_type"], INVOICE_DOCUMENT_TYPE);
    let listed = list_transmissions(w.db(), w.org, invoice.id).await.unwrap();
    assert_eq!(listed, [queued]);
    assert_eq!(SendViaPeppol::NAME, "peppol.send");
    assert_eq!(SendViaPeppol::PERMISSION, kernel::Permission::InvoicesIssue);
    w.drop().await;
}

#[tokio::test]
async fn r5_every_refusal_has_its_code() {
    let w = World::new("NL", "12345678").await;
    assert_eq!(
        [RECEIVER_MISSING, SENDER_INVALID, ALREADY_SENT],
        [
            "peppol_receiver_missing",
            "peppol_sender_invalid",
            "peppol_already_sent"
        ]
    );
    let client = w.client(Some("87654321"), None).await;
    let draft = w.draft(client, "invoice").await;
    assert_eq!(
        code(w.run(send(&draft)).await),
        (409, "not_exportable_status")
    );
    let quote = w.draft(client, "quote").await;
    assert_eq!(
        code(w.run(send(&quote)).await),
        (409, "not_exportable_kind")
    );
    let anonymous = w.issued(w.client(None, None).await).await;
    assert_eq!(
        code(w.run(send(&anonymous)).await),
        (409, RECEIVER_MISSING.as_str())
    );
    let foreign_client = w.client(None, Some(&be_vat())).await;
    let foreign = w.issued(foreign_client).await;
    let refused = code(w.run(send(&foreign)).await);
    assert_eq!(refused, (409, "peppol_identifier_invalid"));
    let ghost = SendViaPeppol {
        document_id: Uuid::new_v4(),
    };
    assert_eq!(code(w.run(ghost).await), (404, "not_found"));
    let invoice = w.issued(client).await;
    assert_eq!(
        code(w.run_as(R::ReadOnly, send(&invoice)).await).1,
        "permission_denied"
    );
    w.run_as(R::Bookkeeper, send(&invoice)).await.unwrap();
    assert_eq!(
        code(w.run(send(&invoice)).await),
        (409, ALREADY_SENT.as_str())
    );
    let sql = "SELECT count(*) FROM peppol_transmissions WHERE document_id = $1";
    assert_eq!(w.scalar::<i64>(sql, invoice.id).await, 1);
    let sql = "SELECT count(*) FROM audit_log WHERE command = 'peppol.send' AND outcome = $1::text \
               AND organization_id = $2";
    let count = |outcome: &'static str| {
        let query = sqlx::query_scalar::<_, i64>(sql)
            .bind(outcome)
            .bind(w.org.as_uuid());
        query.fetch_one(w.db().pool())
    };
    assert_eq!(count("ok").await.unwrap(), 1);
    assert_eq!(count("error").await.unwrap(), 6);
    assert_eq!(count("denied").await.unwrap(), 1);
    w.drop().await;
}

#[tokio::test]
async fn r5_a_seller_identifier_that_is_no_participant_is_refused() {
    let w = World::new("BE", "ABC123").await;
    let client = w.client(Some("87654321"), None).await;
    let invoice = w.issued(client).await;
    assert_eq!(
        code(w.run(send(&invoice)).await),
        (409, SENDER_INVALID.as_str())
    );
    w.drop().await;
}

#[tokio::test]
async fn r5_the_row_and_its_event_commit_together() {
    let w = World::new("NL", "12345678").await;
    let invoice = w.issued(w.client(Some("87654321"), None).await).await;
    let mut batch = Batch::begin(w.db(), w.actor(), w.org, R::Owner)
        .await
        .unwrap();
    let queued = batch.run(send(&invoice)).await.unwrap();
    let sql = "SELECT (SELECT count(*) FROM peppol_transmissions WHERE id = $1) \
               + (SELECT count(*) FROM outbox_events WHERE payload->>'transmission_id' = $1::text)";
    let inside: i64 = sqlx::query_scalar(sql)
        .bind(queued.id)
        .fetch_one(batch.conn())
        .await
        .unwrap();
    assert_eq!(inside, 2);
    let error = kernel::AppError::Internal("abandoned".into());
    batch.fail("peppol.send", &json!({}), &error).await;
    assert_eq!(w.scalar::<i64>(sql, queued.id).await, 0);
    w.drop().await;
}

#[tokio::test]
async fn r4_e4_only_live_transmissions_are_unique() {
    let w = World::new("NL", "12345678").await;
    let invoice = w.issued(w.client(Some("87654321"), None).await).await;
    let first = w.run(send(&invoice)).await.unwrap();
    let copy = "INSERT INTO peppol_transmissions (tenant_id, document_id, receiver_scheme, \
                receiver_value, document_type, ubl_sha256, ubl, status) \
                SELECT tenant_id, document_id, receiver_scheme, receiver_value, document_type, \
                ubl_sha256, ubl, $2 FROM peppol_transmissions WHERE id = $1";
    let insert = |status: &'static str| {
        let query = sqlx::query(copy).bind(first.id).bind(status);
        query.execute(w.db().pool())
    };
    let error = insert("queued").await.unwrap_err();
    let unique = error.as_database_error().unwrap().code();
    assert_eq!(unique.as_deref(), Some("23505"));
    insert("failed").await.unwrap();
    insert("not_registered").await.unwrap();
    for status in ["failed", "not_registered"] {
        let sql = "UPDATE peppol_transmissions SET status = $2, error_code = 'peppol_disabled' \
                   WHERE id = $1";
        let query = sqlx::query(sql).bind(first.id).bind(status);
        query.execute(w.db().pool()).await.unwrap();
        let again = w.run(send(&invoice)).await.unwrap();
        assert_ne!(again.id, first.id);
        assert_eq!(again.status, "queued");
        let listed = list_transmissions(w.db(), w.org, invoice.id).await.unwrap();
        assert_eq!(listed[0], again);
        let sql = "UPDATE peppol_transmissions SET status = 'failed', \
                   error_code = 'peppol_disabled' WHERE id = $1";
        let query = sqlx::query(sql).bind(again.id);
        let done = query.execute(w.db().pool()).await.unwrap();
        assert_eq!(done.rows_affected(), 1);
    }
    let ghost = list_transmissions(w.db(), w.org, Uuid::new_v4()).await;
    assert_eq!(code(ghost), (404, "not_found"));
    w.drop().await;
}

#[tokio::test]
async fn r2_newest_first_ignores_clock_steps() {
    let w = World::new("NL", "12345678").await;
    let invoice = w.issued(w.client(Some("87654321"), None).await).await;
    let first = w.run(send(&invoice)).await.unwrap();
    let sql = "UPDATE peppol_transmissions SET status = 'failed', error_code = 'peppol_disabled', \
               created_at = now() + interval '1 hour' WHERE id = $1";
    let query = sqlx::query(sql).bind(first.id);
    query.execute(w.db().pool()).await.unwrap();
    let second = w.run(send(&invoice)).await.unwrap();
    let listed = list_transmissions(w.db(), w.org, invoice.id).await.unwrap();
    let ids: Vec<Uuid> = listed.iter().map(|row| row.id).collect();
    assert_eq!(ids, [second.id, first.id]);
    assert!(listed[1].created_at > listed[0].created_at);
    w.drop().await;
}

#[tokio::test]
async fn e3_a_credit_note_uses_the_credit_note_document_type() {
    let w = World::new("NL", "12345678").await;
    let invoice = w.issued(w.client(Some("87654321"), None).await).await;
    let note = w.credit_note(&invoice).await;
    let queued = w.run(send(&note)).await.unwrap();
    assert_eq!(queued.document_type, CREDIT_NOTE_DOCUMENT_TYPE);
    assert_eq!(queued.receiver, RECEIVER);
    let sql = "SELECT ubl FROM peppol_transmissions WHERE id = $1";
    let stored: String = w.scalar(sql, queued.id).await;
    assert!(stored.contains("<CreditNote "), "{stored}");
    w.run(send(&invoice)).await.unwrap();
    w.drop().await;
}
