#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use documents::{AddLine, CreateDocument, Document, HeaderInput, LineInput, LineVat};
use invoicing::{AcceptQuote, CreditInvoice, DeclineQuote, IssueInvoice, SendQuote};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId, UserId};
use mail::send::{MAX_ATTACHMENT_BYTES, check_size};
use mail::templates::{DISCLOSURE_EN, DISCLOSURE_NL};
use mail::{Attachment, MailView, SendDocumentMail};
use org::{ProfileAddressInput, ProfileInput, UpdateProfile, get_profile};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

type Fields = Vec<(String, &'static str)>;

const REQ: &str = "required";
const LEN: &str = "invalid_length";
const EMAIL: &str = "invalid_email";
const HEADER: &str = "mail_header_invalid";
const ATTACH: &str = "mail_attachment_required";

fn s(value: &str) -> Option<String> {
    Some(value.to_string())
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
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Alpha', 'alpha') RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO users (email, display_name) \
                   VALUES ('owner@example.com', 'Owner') RETURNING id";
        let user: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO clients (organization_id, kind, name, coc_number, email) \
                   VALUES ($1, 'company', 'Fictional Buyer BV', '87654321', \
                   'buyer@example.com') RETURNING id";
        let client = sqlx::query_scalar(sql)
            .bind(org)
            .fetch_one(pool)
            .await
            .unwrap();
        let world = World {
            test_db,
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
            client,
        };
        let version = get_profile(world.db(), world.org).await.unwrap().version;
        let profile = ProfileInput {
            legal_name: s("Fictional Seller BV"),
            address: ProfileAddressInput {
                street: s("Teststraat 1"),
                postal_code: s("1234 AB"),
                city: s("Teststad"),
                country_code: s("NL"),
            },
            vat_number: s("NL123456789B01"),
            coc_number: s("12345678"),
            iban: s("BE68539007547034"),
            email: s("office@example.com"),
            ..ProfileInput::default()
        };
        let update = UpdateProfile {
            expected_version: version,
            profile,
        };
        world.run(update).await.unwrap();
        world
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    fn actor(&self, kind: ActorKind) -> Actor {
        Actor {
            user_id: self.user,
            kind,
        }
    }

    async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        let actor = self.actor(ActorKind::Human);
        execute(self.db(), actor, self.org, R::Owner, cmd).await
    }

    async fn draft(&self, kind: &str, locale: Option<&str>) -> Document {
        let header = HeaderInput {
            client_id: self.client,
            locale: locale.map(String::from),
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
            quantity: "1".into(),
            unit: "hour".into(),
            unit_price: "80.00".into(),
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

    async fn invoice(&self, locale: Option<&str>) -> Document {
        let draft = self.draft("invoice", locale).await;
        self.issue(&draft).await
    }

    async fn quote(&self) -> Document {
        let draft = self.draft("quote", None).await;
        let send = SendQuote {
            id: draft.id,
            expected_version: draft.version,
            issue_date: s("2026-03-02"),
            valid_days: Some(30),
        };
        self.run(send).await.unwrap()
    }

    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn request(document: Uuid) -> SendDocumentMail {
    SendDocumentMail {
        document_id: document,
        to: vec!["buyer@example.com".into()],
        cc: Vec::new(),
        subject: "Factuur F-2026-0001".into(),
        body: "Beste klant,\n\nZie de bijlage.".into(),
        attach_pdf: true,
        attach_ubl: true,
    }
}

fn fields(error: AppError) -> Fields {
    let AppError::Validation { fields } = error else {
        unreachable!("{error:?}")
    };
    fields.into_iter().map(|f| (f.field, f.code)).collect()
}

fn one(field: &str, code: &'static str) -> Fields {
    vec![(field.to_string(), code)]
}

fn many(count: usize) -> Vec<String> {
    (0..count).map(|n| format!("r{n}@example.com")).collect()
}

fn edited(id: Uuid, overrides: Value) -> SendDocumentMail {
    let mut input = serde_json::to_value(request(id)).unwrap();
    for (key, value) in overrides.as_object().unwrap() {
        input[key] = value.clone();
    }
    serde_json::from_value(input).unwrap()
}

#[tokio::test]
async fn r6_e2_every_invalid_input_is_refused_before_anything_is_stored() {
    let w = World::new().await;
    let id = w.invoice(None).await.id;
    let injected = "buyer@example.com\r\nBcc: spy@example.com";
    let mixed = json!(["nope", "ok@example.com", injected]);
    let two = vec![("to[0]".into(), EMAIL), ("to[2]".into(), EMAIL)];
    let cases = [
        (json!({ "to": [] }), one("to", REQ)),
        (json!({ "to": many(6) }), one("to", LEN)),
        (json!({ "to": mixed }), two),
        (json!({ "to": ["a@b@c"] }), one("to[0]", EMAIL)),
        (json!({ "to": ["ok@example.com\r\n"] }), one("to[0]", EMAIL)),
        (json!({ "to": ["a b@example.com"] }), one("to[0]", EMAIL)),
        (json!({ "cc": many(6) }), one("cc", LEN)),
        (json!({ "cc": [injected] }), one("cc[0]", EMAIL)),
        (json!({ "subject": " " }), one("subject", REQ)),
        (json!({ "subject": "x".repeat(201) }), one("subject", LEN)),
        (
            json!({ "subject": "F\r\nBcc: spy@example.com" }),
            one("subject", HEADER),
        ),
        (json!({ "subject": "a\nb" }), one("subject", HEADER)),
        (json!({ "body": "\n" }), one("body", REQ)),
        (json!({ "body": "x".repeat(20_001) }), one("body", LEN)),
        (
            json!({ "attach_pdf": false, "attach_ubl": false }),
            one("attach_pdf", ATTACH),
        ),
    ];
    for (overrides, expected) in cases {
        let refused = w.run(edited(id, overrides)).await.unwrap_err();
        assert_eq!(refused.status_code(), 422);
        assert_eq!(fields(refused), expected);
    }
    assert_eq!(w.count("SELECT count(*) FROM mail_messages").await, 0);
    let events = "SELECT count(*) FROM outbox_events WHERE topic = 'mail.queued'";
    assert_eq!(w.count(events).await, 0);
    let widest = SendDocumentMail {
        to: vec![" Buyer@Example.COM ".into(), "b@example.com".into()],
        cc: many(5),
        subject: "é".repeat(200),
        body: "é".repeat(20_000),
        ..request(id)
    };
    let sent = w.run(widest).await.unwrap();
    assert_eq!(sent.to, ["buyer@example.com", "b@example.com"]);
    assert_eq!(sent.cc, many(5));
    let full = edited(id, json!({ "to": many(5) }));
    assert_eq!(w.run(full).await.unwrap().to.len(), 5);
    w.drop().await;
}

#[tokio::test]
async fn r6_only_issued_invoices_and_credit_notes_or_sent_and_accepted_quotes_are_sendable() {
    let w = World::new().await;
    let draft = w.draft("invoice", None).await;
    let refused = w.run(request(draft.id)).await.unwrap_err();
    assert_eq!(
        (refused.code(), refused.status_code()),
        ("mail_document_not_sendable", 409)
    );
    let issued = w.issue(&draft).await;
    let credit = CreditInvoice {
        id: issued.id,
        expected_version: issued.version,
    };
    let credit = w.run(credit).await.unwrap();
    let refused = w.run(request(credit.id)).await.unwrap_err();
    assert_eq!(refused.code(), "mail_document_not_sendable");
    let credit = w.issue(&credit).await;
    let queued = w.run(request(credit.id)).await.unwrap();
    assert_eq!(queued.attachments.len(), 2);
    let quote_draft = w.draft("quote", None).await;
    let refused = w.run(request(quote_draft.id)).await.unwrap_err();
    assert_eq!(refused.code(), "mail_document_not_sendable");
    let quote = w.quote().await;
    let refused = w.run(request(quote.id)).await.unwrap_err();
    assert_eq!(
        (refused.code(), refused.status_code()),
        ("mail_ubl_not_available", 409)
    );
    let pdf_only = edited(quote.id, json!({ "attach_ubl": false }));
    let sent = w.run(pdf_only.clone()).await.unwrap();
    assert_eq!(sent.attachments.len(), 1);
    assert_eq!(sent.attachments[0].content_type, "application/pdf");
    let accept = AcceptQuote {
        id: quote.id,
        expected_version: quote.version,
    };
    w.run(accept).await.unwrap();
    assert_eq!(w.run(pdf_only).await.unwrap().status, "queued");
    let declined = w.quote().await;
    let decline = DeclineQuote {
        id: declined.id,
        expected_version: declined.version,
    };
    w.run(decline).await.unwrap();
    let refused = w.run(edited(declined.id, json!({ "attach_ubl": false })));
    assert_eq!(
        refused.await.unwrap_err().code(),
        "mail_document_not_sendable"
    );
    let missing = w.run(request(Uuid::new_v4())).await.unwrap_err();
    assert_eq!(missing, AppError::NotFound);
    let ubl_only = edited(issued.id, json!({ "attach_pdf": false }));
    let sent = w.run(ubl_only).await.unwrap();
    assert_eq!(sent.attachments.len(), 1);
    assert_eq!(sent.attachments[0].content_type, "application/xml");
    w.drop().await;
}

#[tokio::test]
async fn r6_attachments_are_rendered_once_and_frozen_with_their_hashes() {
    let w = World::new().await;
    let invoice = w.invoice(None).await;
    let view = w.run(request(invoice.id)).await.unwrap();
    let ubl = einvoice::to_ubl(&invoice).unwrap();
    let number = invoice.number.clone().unwrap();
    let names: Vec<(&str, &str)> = view
        .attachments
        .iter()
        .map(|file| (file.file_name.as_str(), file.content_type.as_str()))
        .collect();
    let pdf_name = format!("{number}.pdf");
    let expected = [
        (pdf_name.as_str(), "application/pdf"),
        (ubl.file_name.as_str(), "application/xml"),
    ];
    assert_eq!(names, expected);
    let sql = "SELECT file_name, bytes, sha256 FROM mail_attachments WHERE mail_id = $1 \
               ORDER BY content_type";
    let stored: Vec<(String, Vec<u8>, Vec<u8>)> = sqlx::query_as(sql)
        .bind(view.id)
        .fetch_all(w.db().pool())
        .await
        .unwrap();
    assert_eq!(stored.len(), 2);
    for ((_, bytes, sha), file) in stored.iter().zip(&view.attachments) {
        assert_eq!(sha, &Sha256::digest(bytes).to_vec());
        assert_eq!(file.size, bytes.len() as i64);
    }
    assert!(stored[0].1.starts_with(b"%PDF-"));
    assert_eq!(stored[1].1, ubl.xml.into_bytes());
    let row: (Option<String>, String, bool, Option<Uuid>, i32) = sqlx::query_as(
        "SELECT reply_to, body, ai_drafted, created_by, attempts FROM mail_messages WHERE id = $1",
    )
    .bind(view.id)
    .fetch_one(w.db().pool())
    .await
    .unwrap();
    let body = "Beste klant,\n\nZie de bijlage.".to_string();
    let expected = (
        s("office@example.com"),
        body,
        false,
        Some(w.user.as_uuid()),
        0,
    );
    assert_eq!(row, expected);
    let expected = MailView {
        id: view.id,
        document_id: invoice.id,
        to: vec!["buyer@example.com".into()],
        cc: Vec::new(),
        subject: "Factuur F-2026-0001".into(),
        ai_drafted: false,
        attachments: view.attachments.clone(),
        status: "queued".into(),
        message_id: None,
        error_code: None,
        attempts: 0,
        created_at: view.created_at.clone(),
        sent_at: None,
    };
    assert_eq!(view, expected);
    w.drop().await;
}

#[tokio::test]
async fn r6_the_event_and_the_audit_are_written_with_the_mail() {
    let w = World::new().await;
    let invoice = w.invoice(None).await;
    let view = w.run(request(invoice.id)).await.unwrap();
    let sql = "SELECT e.subject_type, e.subject_id, e.payload, a.command, a.subject_id, \
               a.input FROM outbox_events e JOIN audit_log a ON a.id = e.audit_id \
               WHERE e.topic = 'mail.queued'";
    type Row = (String, Uuid, Value, String, Uuid, Value);
    let rows: Vec<Row> = sqlx::query_as(sql).fetch_all(w.db().pool()).await.unwrap();
    assert_eq!(rows.len(), 1);
    let (kind, subject, payload, command, audited, recorded) = rows[0].clone();
    assert_eq!((kind.as_str(), subject), ("document", invoice.id));
    assert_eq!(payload, json!({ "mail_id": view.id }));
    assert_eq!(
        (command.as_str(), audited),
        ("mail.send_document", invoice.id)
    );
    let expected_input = json!({
        "document_id": invoice.id,
        "to": ["buyer@example.com"],
        "cc": [],
        "subject": "Factuur F-2026-0001",
        "attach_pdf": true,
        "attach_ubl": true,
    });
    assert_eq!(recorded["input"], expected_input);
    let output = &recorded["output"];
    assert_eq!(output["ai_drafted"], false);
    assert_eq!(output["to"], json!(["buyer@example.com"]));
    let files: Vec<&str> = output["attachments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["file_name"].as_str().unwrap())
        .collect();
    let number = invoice.number.unwrap();
    assert_eq!(files, [format!("{number}.pdf"), format!("{number}.xml")]);
    let text = recorded.to_string();
    assert!(!text.contains("Zie de bijlage"), "{text}");
    assert!(output.get("body").is_none());
    let refused = edited(invoice.id, json!({ "subject": "" }));
    w.run(refused).await.unwrap_err();
    let sql = "SELECT input FROM audit_log WHERE command = 'mail.send_document' \
               AND outcome = 'error'";
    let failed: Value = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert!(!failed.to_string().contains("Zie de bijlage"), "{failed}");
    let events = "SELECT count(*) FROM outbox_events WHERE topic = 'mail.queued'";
    assert_eq!(w.count(events).await, 1);
    w.drop().await;
}

#[tokio::test]
async fn r6_ai_and_agent_actors_mark_the_mail_and_append_the_disclosure() {
    let w = World::new().await;
    let dutch = w.invoice(None).await;
    let english = w.invoice(Some("en")).await;
    let cases = [
        (ActorKind::Ai, dutch.id, Some(DISCLOSURE_NL)),
        (ActorKind::Agent, english.id, Some(DISCLOSURE_EN)),
        (ActorKind::Human, english.id, None),
    ];
    for (kind, document, disclosure) in cases {
        let actor = w.actor(kind);
        let view = execute(w.db(), actor, w.org, R::Owner, request(document));
        let view = view.await.unwrap();
        assert_eq!(view.ai_drafted, disclosure.is_some());
        let sql = "SELECT body FROM mail_messages WHERE id = $1";
        let query = sqlx::query_scalar::<_, String>(sql).bind(view.id);
        let body = query.fetch_one(w.db().pool()).await.unwrap();
        let expected = match disclosure {
            Some(line) => format!("Beste klant,\n\nZie de bijlage.\n\n{line}"),
            None => "Beste klant,\n\nZie de bijlage.".into(),
        };
        assert_eq!(body, expected);
    }
    let longest = edited(dutch.id, json!({ "body": "x".repeat(20_000) }));
    let ai = w.actor(ActorKind::Ai);
    let refused = execute(w.db(), ai, w.org, R::Owner, longest)
        .await
        .unwrap_err();
    assert_eq!(fields(refused), one("body", LEN));
    let readonly = execute(w.db(), ai, w.org, R::ReadOnly, request(dutch.id)).await;
    assert_eq!(readonly.unwrap_err().code(), "permission_denied");
    w.drop().await;
}

#[test]
fn e4_the_attachments_are_capped_at_fifteen_mebibytes() {
    assert_eq!(MAX_ATTACHMENT_BYTES, 15_728_640);
    let file = |size: usize| Attachment {
        file_name: "F-2026-0001.pdf".into(),
        content_type: "application/pdf".into(),
        bytes: vec![0; size],
    };
    assert_eq!(check_size(&[]), Ok(()));
    assert_eq!(check_size(&[file(MAX_ATTACHMENT_BYTES)]), Ok(()));
    let half = MAX_ATTACHMENT_BYTES / 2;
    assert_eq!(check_size(&[file(half), file(half)]), Ok(()));
    let refused = check_size(&[file(half), file(half + 1)]).unwrap_err();
    assert_eq!(
        (refused.code(), refused.status_code()),
        ("mail_too_large", 409)
    );
    let refused = check_size(&[file(MAX_ATTACHMENT_BYTES + 1)]).unwrap_err();
    assert_eq!(refused.code(), "mail_too_large");
}
