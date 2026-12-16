#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{AddLine, CreateDocument, Document, HeaderInput, LineInput, LineVat};
use invoicing::{AcceptQuote, ConvertQuote, CreditInvoice, DeclineQuote, IssueInvoice, SendQuote};
use kernel::{Actor, ActorKind, AppResult, MembershipRole, TenantId, UserId};
use org::{ProfileAddressInput, ProfileInput, UpdateProfile, get_profile};
use serde_json::{Value, json};
use sqlx::types::Uuid;

const CLIENT_NAME: &str = "Buyer Example BV";
const CLIENT_EMAIL: &str = "buyer@example.com";

fn s(value: &str) -> Option<String> {
    Some(value.to_string())
}

fn iban(bban: &str) -> String {
    let digits: String = format!("{bban}NL00")
        .chars()
        .map(|c| match c {
            '0'..='9' => c.to_string(),
            _ => (u32::from(c) - u32::from('A') + 10).to_string(),
        })
        .collect();
    let rest = digits
        .bytes()
        .fold(0, |rest, digit| (rest * 10 + u64::from(digit - b'0')) % 97);
    format!("NL{:02}{bban}", 98 - rest)
}

fn profile() -> ProfileInput {
    ProfileInput {
        legal_name: s("Seller Example BV"),
        address: ProfileAddressInput {
            street: s("Voorbeeldstraat 1"),
            postal_code: s("1234 AB"),
            city: s("Voorbeeldstad"),
            country_code: s("NL"),
        },
        vat_number: s("NL123456789B01"),
        coc_number: s("12345678"),
        iban: Some(iban("ZZZZ0000000001")),
        ..ProfileInput::default()
    }
}

fn line() -> LineInput {
    LineInput::item(
        "Design",
        "1",
        "piece",
        "100.00",
        LineVat {
            category: "S".into(),
            basis_points: 2100,
        },
    )
}

type EventRow = (String, Option<String>, Option<Uuid>, Value, bool);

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
        let sql = "INSERT INTO users (email, display_name) VALUES ('ann@example.com', 'Ann') \
                   RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name, email, payment_term_days) \
                   VALUES ($1, 'company', $2, $3, 14) RETURNING id";
        let query = sqlx::query_scalar(sql)
            .bind(org)
            .bind(CLIENT_NAME)
            .bind(CLIENT_EMAIL);
        let client = query.fetch_one(pool).await.unwrap();
        let world = World {
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
            client,
            test_db,
        };
        let version = get_profile(world.db(), world.org).await.unwrap().version;
        let update = UpdateProfile {
            expected_version: version,
            profile: profile(),
        };
        world.run(update).await.unwrap();
        world
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, self.org, MembershipRole::Owner, cmd).await
    }

    async fn draft(&self, kind: &str) -> Document {
        let header = HeaderInput {
            client_id: self.client,
            locale: None,
            discount_basis_points: None,
            notes: None,
            buyer_reference: None,
            subject: None,
            intro: None,
        };
        let create = CreateDocument {
            kind: kind.into(),
            header,
        };
        let document = self.run(create).await.unwrap();
        let add = AddLine {
            id: document.id,
            expected_version: document.version,
            line: line(),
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

    async fn sent_quote(&self) -> Document {
        let draft = self.draft("quote").await;
        let send = SendQuote {
            id: draft.id,
            expected_version: draft.version,
            issue_date: s("2026-03-02"),
            valid_days: None,
        };
        self.run(send).await.unwrap()
    }

    async fn events(&self) -> Vec<EventRow> {
        let sql = "SELECT e.topic, e.subject_type, e.subject_id, e.payload, \
                   a.command = CASE e.topic \
                   WHEN 'document.issued' THEN 'documents.issue' \
                   WHEN 'document.credited' THEN 'documents.credit_invoice' \
                   WHEN 'quote.sent' THEN 'documents.send_quote' \
                   WHEN 'quote.accepted' THEN 'documents.accept_quote' \
                   WHEN 'quote.converted' THEN 'documents.convert_quote' END \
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

fn event(topic: &str, subject: Uuid, payload: Value) -> EventRow {
    (topic.into(), s("document"), Some(subject), payload, true)
}

fn private(rows: &[EventRow]) {
    for (_, _, _, payload, _) in rows {
        let text = payload.to_string();
        assert!(!text.contains(CLIENT_NAME), "{text}");
        assert!(!text.contains(CLIENT_EMAIL), "{text}");
        assert!(!text.contains("Seller"), "{text}");
    }
}

#[tokio::test]
async fn r3_issuing_and_crediting_emit_their_events() {
    let w = World::new().await;
    let invoice = w.issue(&w.draft("invoice").await).await;
    let number = invoice.number.clone().unwrap();
    let credit = CreditInvoice {
        id: invoice.id,
        expected_version: invoice.version,
    };
    let note = w.run(credit).await.unwrap();
    let issued_note = w.issue(&note).await;
    let rows = w.events().await;
    let expected = vec![
        event(
            "document.issued",
            invoice.id,
            json!({ "document_id": invoice.id, "kind": "invoice", "number": number }),
        ),
        event(
            "document.credited",
            note.id,
            json!({ "credit_note_id": note.id, "invoice_id": invoice.id, "invoice_number": number }),
        ),
        event(
            "document.issued",
            note.id,
            json!({
                "document_id": note.id,
                "kind": "credit_note",
                "number": issued_note.number.unwrap(),
            }),
        ),
    ];
    assert_eq!(rows, expected);
    private(&rows);
    w.drop().await;
}

#[tokio::test]
async fn r3_quote_commands_emit_their_events() {
    let w = World::new().await;
    let quote = w.sent_quote().await;
    let number = quote.number.clone().unwrap();
    let accept = AcceptQuote {
        id: quote.id,
        expected_version: quote.version,
        signer_name: "Ann Example".into(),
        signer_email: None,
        include_optional: None,
        quantities: None,
        allow_expired: Some(true),
    };
    let accepted = w.run(accept).await.unwrap();
    let acceptance = accepted.acceptance.clone().unwrap();
    let convert = ConvertQuote {
        id: accepted.id,
        expected_version: accepted.version,
        include_optional: None,
        quantities: None,
    };
    let invoice = w.run(convert).await.unwrap();
    let rows = w.events().await;
    let expected = vec![
        event(
            "quote.sent",
            quote.id,
            json!({ "document_id": quote.id, "number": number }),
        ),
        event(
            "quote.accepted",
            quote.id,
            json!({ "document_id": quote.id, "number": number,
                    "accepted_at": acceptance.accepted_at, "channel": "manual",
                    "gross": acceptance.totals.totals.payable }),
        ),
        event(
            "quote.converted",
            invoice.id,
            json!({ "quote_id": quote.id, "invoice_id": invoice.id }),
        ),
    ];
    assert_eq!(rows, expected);
    private(&rows);
    w.drop().await;
}

#[tokio::test]
async fn r3_declining_a_quote_and_failed_commands_emit_nothing() {
    let w = World::new().await;
    let quote = w.sent_quote().await;
    let decline = DeclineQuote {
        id: quote.id,
        expected_version: quote.version,
    };
    w.run(decline).await.unwrap();
    let stale = AcceptQuote {
        id: quote.id,
        expected_version: quote.version,
        signer_name: "Ann Example".into(),
        signer_email: None,
        include_optional: None,
        quantities: None,
        allow_expired: Some(true),
    };
    assert!(w.run(stale).await.is_err());
    let topics: Vec<String> = w.events().await.into_iter().map(|row| row.0).collect();
    assert_eq!(topics, ["quote.sent"]);
    w.drop().await;
}
