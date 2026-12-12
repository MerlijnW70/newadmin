#![cfg(test)]

use std::sync::Arc;
use std::time::Duration;

use commands::{Command, execute};
use config::OutboxSettings;
use db::{Db, TestDb};
use documents::{AddLine, CreateDocument, HeaderInput, LineInput, LineVat};
use invoicing::IssueInvoice;
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, TenantId, UserId};
use mail::sender::{HANDLER, PAYLOAD_INVALID, mail_of};
use mail::{
    DisabledMailer, MailError, MailSender, MailView, Mailbox, MemoryMailer, SendDocumentMail,
    SharedMailer, list_mail,
};
use org::{ProfileAddressInput, ProfileInput, UpdateProfile, get_profile};
use outbox::{DeliveryReport, Handler, HandlerError, OutboxEvent, Registry};
use serde_json::{Value, json};
use tokio::time::timeout;
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(30);
const FROM: &str = "billing@example.com";

type EventRow = (i32, String, String, Option<String>);

fn s(value: &str) -> Option<String> {
    Some(value.to_string())
}

struct World {
    test_db: TestDb,
    org: TenantId,
    other: TenantId,
    user: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let mut orgs = Vec::new();
        for slug in ["alpha", "beta"] {
            let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
            let query = sqlx::query_scalar(sql).bind(slug);
            let org: Uuid = query.fetch_one(pool).await.unwrap();
            orgs.push(TenantId::from_uuid(org));
        }
        let sql = "INSERT INTO users (email, display_name) \
                   VALUES ('owner@example.com', 'Owner') RETURNING id";
        let user: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let world = World {
            test_db,
            org: orgs[0],
            other: orgs[1],
            user: UserId::from_uuid(user),
        };
        world.profile("Fictional Seller BV").await;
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
        execute(self.db(), actor, self.org, R::Owner, cmd).await
    }

    async fn profile(&self, legal_name: &str) {
        let version = get_profile(self.db(), self.org).await.unwrap().version;
        let profile = ProfileInput {
            legal_name: s(legal_name),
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
        self.run(update).await.unwrap();
    }

    async fn queued(&self) -> MailView {
        let sql = "INSERT INTO clients (organization_id, kind, name, coc_number, email) \
                   VALUES ($1, 'company', 'Fictional Buyer BV', '87654321', \
                   'buyer@example.com') RETURNING id";
        let query = sqlx::query_scalar(sql).bind(self.org.as_uuid());
        let client: Uuid = query.fetch_one(self.db().pool()).await.unwrap();
        let header = HeaderInput {
            client_id: client,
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
        let document = self.run(add).await.unwrap();
        let issue = IssueInvoice {
            id: document.id,
            expected_version: document.version,
            issue_date: s("2026-03-02"),
        };
        let document = self.run(issue).await.unwrap();
        let send = SendDocumentMail {
            document_id: document.id,
            to: vec!["buyer@example.com".into()],
            cc: vec!["copy@example.com".into()],
            subject: "Factuur F-2026-0001".into(),
            body: "Beste klant,\n\nZie de bijlage.".into(),
            attach_pdf: true,
            attach_ubl: true,
        };
        self.run(send).await.unwrap()
    }

    fn sender(&self, mailer: SharedMailer) -> MailSender {
        MailSender::new(self.db().clone(), mailer, FROM.into())
    }

    async fn tick(&self, mailer: SharedMailer) -> DeliveryReport {
        let registry = Registry::new(vec![Arc::new(self.sender(mailer))]).unwrap();
        let settings = OutboxSettings::default();
        let work = async {
            self.route(&registry).await;
            outbox::deliver(self.db(), &registry, &settings)
                .await
                .unwrap()
        };
        timeout(WAIT, work).await.unwrap()
    }

    async fn route(&self, registry: &Registry) {
        outbox::route(self.db(), registry, 50).await.unwrap();
        let sql = "UPDATE outbox_deliveries d SET available_at = '-infinity' \
                   FROM outbox_events e WHERE e.id = d.event_id \
                   AND d.status = 'pending' AND d.available_at = e.routed_at";
        sqlx::query(sql).execute(self.db().pool()).await.unwrap();
    }

    async fn release(&self) {
        let sql = "UPDATE outbox_deliveries SET available_at = '-infinity' \
                   WHERE status = 'pending'";
        sqlx::query(sql).execute(self.db().pool()).await.unwrap();
    }

    async fn state(&self, view: &MailView) -> MailView {
        let all = list_mail(self.db(), self.org, view.document_id).await;
        let all = all.unwrap();
        all.into_iter().find(|found| found.id == view.id).unwrap()
    }

    async fn events(&self, id: Uuid) -> Vec<EventRow> {
        let sql = "SELECT attempt, from_status, to_status, error_code \
                   FROM mail_events WHERE mail_id = $1 ORDER BY id";
        let query = sqlx::query_as(sql).bind(id);
        query.fetch_all(self.db().pool()).await.unwrap()
    }

    fn event(&self, tenant: TenantId, payload: Value) -> OutboxEvent {
        OutboxEvent {
            id: Uuid::new_v4(),
            tenant,
            topic: "mail.queued".into(),
            subject: None,
            payload,
            created_at: "2026-03-02T00:00:00.000000Z".into(),
        }
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn row(attempt: i32, to: &str, code: Option<&str>) -> EventRow {
    (attempt, "queued".into(), to.into(), code.map(String::from))
}

#[tokio::test]
async fn r7_e1_a_queued_mail_is_sent_with_its_frozen_content() {
    let w = World::new().await;
    let queued = w.queued().await;
    let sql = "UPDATE clients SET email = 'changed@example.com', name = 'Renamed BV'";
    sqlx::query(sql).execute(w.db().pool()).await.unwrap();
    w.profile("Renamed Seller BV").await;
    let sql = "UPDATE organizations SET name = 'Renamed'";
    sqlx::query(sql).execute(w.db().pool()).await.unwrap();
    let mailer = Arc::new(MemoryMailer::new());
    let report = w.tick(mailer.clone()).await;
    assert_eq!((report.claimed, report.delivered), (1, 1));
    let sent = w.state(&queued).await;
    assert_eq!(sent.status, "sent");
    assert_eq!(sent.message_id, Some(format!("{}@example.com", queued.id)));
    assert_eq!((sent.error_code.clone(), sent.attempts), (None, 1));
    assert!(sent.sent_at.is_some());
    let mails = mailer.sent();
    assert_eq!(mails.len(), 1);
    let mail = &mails[0];
    assert_eq!(mail.id, queued.id);
    assert_eq!(mail.from, Mailbox::named("Fictional Seller BV", FROM));
    assert_eq!(mail.reply_to, Some(Mailbox::address("office@example.com")));
    assert_eq!(mail.to, ["buyer@example.com"]);
    assert_eq!(mail.cc, ["copy@example.com"]);
    assert_eq!(mail.subject, "Factuur F-2026-0001");
    assert_eq!(mail.text_body, "Beste klant,\n\nZie de bijlage.");
    let sql = "SELECT file_name, content_type, bytes FROM mail_attachments \
               WHERE mail_id = $1 ORDER BY content_type";
    let stored: Vec<(String, String, Vec<u8>)> = sqlx::query_as(sql)
        .bind(queued.id)
        .fetch_all(w.db().pool())
        .await
        .unwrap();
    let attached: Vec<(String, String, Vec<u8>)> = mail
        .attachments
        .iter()
        .map(|file| {
            (
                file.file_name.clone(),
                file.content_type.clone(),
                file.bytes.clone(),
            )
        })
        .collect();
    assert_eq!(attached, stored);
    assert_eq!(attached[0].1, "application/pdf");
    assert_eq!(w.events(queued.id).await, [row(1, "sent", None)]);
    w.drop().await;
}

#[tokio::test]
async fn r7_retryable_errors_keep_it_queued_until_it_is_sent() {
    let w = World::new().await;
    let queued = w.queued().await;
    let mailer = Arc::new(MemoryMailer::new());
    mailer.fail(MailError::Retryable(mail::mailer::SMTP_UNAVAILABLE));
    mailer.fail(MailError::Retryable(mail::mailer::SMTP_DEFERRED));
    assert_eq!(w.tick(mailer.clone()).await.retried, 1);
    let waiting = w.state(&queued).await;
    assert_eq!(waiting.status, "queued");
    let code = waiting.error_code.as_deref();
    assert_eq!((code, waiting.attempts), (Some("mail_smtp_unavailable"), 1));
    let sql = "SELECT status, attempts, last_error FROM outbox_deliveries";
    let query = sqlx::query_as::<_, (String, i32, Option<String>)>(sql);
    let delivery = query.fetch_one(w.db().pool()).await.unwrap();
    let last = Some("mail_smtp_unavailable".to_string());
    assert_eq!(delivery, ("pending".into(), 1, last));
    w.release().await;
    assert_eq!(w.tick(mailer.clone()).await.retried, 1);
    let code = w.state(&queued).await.error_code;
    assert_eq!(code.as_deref(), Some("mail_smtp_deferred"));
    w.release().await;
    assert_eq!(w.tick(mailer.clone()).await.delivered, 1);
    let sent = w.state(&queued).await;
    let summary = (sent.status.as_str(), sent.error_code, sent.attempts);
    assert_eq!(summary, ("sent", None, 3));
    let expected = [
        row(1, "queued", Some("mail_smtp_unavailable")),
        row(2, "queued", Some("mail_smtp_deferred")),
        row(3, "sent", None),
    ];
    assert_eq!(w.events(queued.id).await, expected);
    assert_eq!(mailer.sent().len(), 1);
    w.drop().await;
}

#[tokio::test]
async fn r7_permanent_errors_fail() {
    let w = World::new().await;
    let queued = w.queued().await;
    let mailer = Arc::new(MemoryMailer::new());
    mailer.fail(MailError::Permanent(mail::mailer::SMTP_REJECTED));
    assert_eq!(w.tick(mailer.clone()).await.delivered, 1);
    let failed = w.state(&queued).await;
    let summary = (failed.status.as_str(), failed.error_code.as_deref());
    assert_eq!(summary, ("failed", Some("mail_smtp_rejected")));
    assert_eq!((failed.message_id, failed.sent_at), (None, None));
    let expected = [row(1, "failed", Some("mail_smtp_rejected"))];
    assert_eq!(w.events(queued.id).await, expected);
    assert!(mailer.sent().is_empty());
    let second = w.queued().await;
    w.tick(Arc::new(DisabledMailer)).await;
    let disabled = w.state(&second).await;
    let summary = (disabled.status.as_str(), disabled.error_code.as_deref());
    assert_eq!(summary, ("failed", Some("mail_disabled")));
    w.drop().await;
}

#[tokio::test]
async fn r7_only_queued_mail_of_the_own_tenant_is_handled() {
    let w = World::new().await;
    let queued = w.queued().await;
    let mailer = Arc::new(MemoryMailer::new());
    let sender = w.sender(mailer.clone());
    assert_eq!((sender.name(), HANDLER), ("mail.sender", "mail.sender"));
    assert_eq!(sender.topics(), ["mail.queued"]);
    let payload = json!({ "mail_id": queued.id });
    assert_eq!(mail_of(&payload), Some(queued.id));
    let foreign = w.event(w.other, payload.clone());
    assert_eq!(
        timeout(WAIT, sender.handle(&foreign)).await.unwrap(),
        Ok(())
    );
    let untouched = w.state(&queued).await;
    assert_eq!(
        (untouched.status.as_str(), untouched.attempts),
        ("queued", 0)
    );
    let own = w.event(w.org, payload);
    assert_eq!(timeout(WAIT, sender.handle(&own)).await.unwrap(), Ok(()));
    assert_eq!(timeout(WAIT, sender.handle(&own)).await.unwrap(), Ok(()));
    let sent = w.state(&queued).await;
    assert_eq!((sent.status.as_str(), sent.attempts), ("sent", 1));
    assert_eq!(w.events(queued.id).await.len(), 1);
    assert_eq!(mailer.sent().len(), 1);
    let ghost = w.event(w.org, json!({ "mail_id": Uuid::new_v4() }));
    assert_eq!(timeout(WAIT, sender.handle(&ghost)).await.unwrap(), Ok(()));
    let invalid = HandlerError::Permanent(PAYLOAD_INVALID.to_string());
    assert_eq!(PAYLOAD_INVALID, "mail_payload_invalid");
    for payload in [
        json!({}),
        json!({ "mail_id": 7 }),
        json!({ "mail_id": "x" }),
    ] {
        let event = w.event(w.org, payload);
        assert_eq!(sender.handle(&event).await, Err(invalid.clone()));
    }
    let mut tx = w.db().tenant_tx(w.other).await.unwrap();
    let sql = "SELECT (SELECT count(*) FROM mail_events) + (SELECT count(*) FROM mail_messages) \
               + (SELECT count(*) FROM mail_attachments)";
    let seen: i64 = sqlx::query_scalar(sql).fetch_one(tx.conn()).await.unwrap();
    tx.rollback().await.unwrap();
    assert_eq!(seen, 0);
    w.drop().await;
}

#[tokio::test]
async fn e3_a_try_that_died_is_picked_up_again_and_counted() {
    let w = World::new().await;
    let queued = w.queued().await;
    let hanging = Arc::new(MemoryMailer::new());
    hanging.hang();
    let sender = w.sender(hanging);
    let own = w.event(w.org, json!({ "mail_id": queued.id }));
    let died = timeout(Duration::from_millis(500), sender.handle(&own)).await;
    assert!(died.is_err());
    let claimed = w.state(&queued).await;
    assert_eq!((claimed.status.as_str(), claimed.attempts), ("queued", 1));
    assert!(w.events(queued.id).await.is_empty());
    let registry = Registry::new(vec![Arc::new(sender)]).unwrap();
    let leased = async {
        w.route(&registry).await;
        let settings = OutboxSettings::default();
        outbox::dispatch::claim(w.db(), &settings).await.unwrap()
    };
    assert_eq!(timeout(WAIT, leased).await.unwrap().len(), 1);
    let mailer = Arc::new(MemoryMailer::new());
    assert_eq!(w.tick(mailer.clone()).await.claimed, 0);
    w.release().await;
    assert_eq!(w.tick(mailer.clone()).await.delivered, 1);
    let sent = w.state(&queued).await;
    assert_eq!((sent.status.as_str(), sent.attempts), ("sent", 2));
    assert_eq!(w.events(queued.id).await, [row(2, "sent", None)]);
    assert_eq!(mailer.sent().len(), 1);
    w.drop().await;
}
