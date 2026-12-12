#![cfg(test)]

use std::sync::Arc;
use std::time::Duration;

use commands::{Command, execute};
use config::OutboxSettings;
use db::{Db, TestDb};
use documents::{AddLine, CreateDocument, Document, HeaderInput, LineInput, LineVat};
use invoicing::IssueInvoice;
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R, TenantId, UserId};
use org::{ProfileAddressInput, ProfileInput, UpdateProfile, get_profile};
use outbox::{DeliveryReport, Handler, HandlerError, OutboxEvent, Registry};
use peppol::sender::transmission_of;
use peppol::sender::{DOCUMENT_TYPE_UNSUPPORTED, HANDLER, NOT_REGISTERED_CODE, PAYLOAD_INVALID};
use peppol::{
    ApError, BILLING_PROCESS, CREDIT_NOTE_DOCUMENT_TYPE, DisabledAccessPoint,
    INVOICE_DOCUMENT_TYPE, MemoryAccessPoint, ParticipantId, PeppolSender, SendViaPeppol,
    SharedAccessPoint, Transmission, list_transmissions,
};
use serde_json::{Value, json};
use tokio::time::timeout;
use uuid::Uuid;

const AP_LOOKUP_BUSY: kernel::Code = kernel::Code::new("ap_lookup_busy");
const AP_BUSY: kernel::Code = kernel::Code::new("ap_busy");
const AP_REJECTED: kernel::Code = kernel::Code::new("ap_rejected");
const AP_UNKNOWN: kernel::Code = kernel::Code::new("ap_unknown");

const WAIT: Duration = Duration::from_secs(30);

type EventRow = (i32, String, String, Option<String>);

fn s(value: &str) -> Option<String> {
    Some(value.to_string())
}

fn receiver() -> ParticipantId {
    ParticipantId::parse("0106:87654321").unwrap()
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
            let org: Uuid = sqlx::query_scalar(sql)
                .bind(slug)
                .fetch_one(pool)
                .await
                .unwrap();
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

    async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, self.org, R::Owner, cmd).await
    }

    async fn queued(&self) -> (Document, Transmission) {
        let sql = "INSERT INTO clients (organization_id, kind, name, coc_number) \
                   VALUES ($1, 'company', 'Fictional Buyer BV', '87654321') RETURNING id";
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
        let send = SendViaPeppol {
            document_id: document.id,
        };
        let transmission = self.run(send).await.unwrap();
        (document, transmission)
    }

    async fn tick(&self, access_point: SharedAccessPoint) -> DeliveryReport {
        let sender = PeppolSender::new(self.db().clone(), access_point);
        let registry = Registry::new(vec![Arc::new(sender)]).unwrap();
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

    async fn state(&self, id: Uuid) -> Transmission {
        let all = list_transmissions(self.db(), self.org, self.document_of(id).await).await;
        all.unwrap()
            .into_iter()
            .find(|found| found.id == id)
            .unwrap()
    }

    async fn document_of(&self, id: Uuid) -> Uuid {
        let sql = "SELECT document_id FROM peppol_transmissions WHERE id = $1";
        let query = sqlx::query_scalar(sql).bind(id);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn events(&self, id: Uuid) -> Vec<EventRow> {
        let sql = "SELECT attempt, from_status, to_status, error_code \
                   FROM peppol_transmission_events WHERE transmission_id = $1 ORDER BY id";
        let query = sqlx::query_as(sql).bind(id);
        query.fetch_all(self.db().pool()).await.unwrap()
    }

    async fn delivery(&self) -> (String, i32, Option<String>) {
        let sql = "SELECT status, attempts, last_error FROM outbox_deliveries";
        let query = sqlx::query_as(sql);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    fn event(&self, tenant: TenantId, payload: Value) -> OutboxEvent {
        OutboxEvent {
            id: Uuid::new_v4(),
            tenant,
            topic: "peppol.transmission_queued".into(),
            subject: None,
            payload,
            created_at: "2026-03-02T00:00:00.000000Z".into(),
        }
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn memory(types: &[&str]) -> Arc<MemoryAccessPoint> {
    let access_point = Arc::new(MemoryAccessPoint::new());
    access_point.register(&receiver(), types);
    access_point
}

fn row(attempt: i32, to: &str, code: Option<&str>) -> EventRow {
    (attempt, "queued".into(), to.into(), code.map(String::from))
}

fn both() -> [&'static str; 2] {
    [INVOICE_DOCUMENT_TYPE, CREDIT_NOTE_DOCUMENT_TYPE]
}

#[tokio::test]
async fn r6_e1_a_reachable_receiver_gets_the_frozen_ubl() {
    let w = World::new().await;
    let (document, queued) = w.queued().await;
    let sql = "UPDATE clients SET coc_number = '11111111', name = 'Renamed BV'";
    sqlx::query(sql).execute(w.db().pool()).await.unwrap();
    let access_point = memory(&both());
    let report = w.tick(access_point.clone()).await;
    assert_eq!((report.claimed, report.delivered), (1, 1));
    let sent = w.state(queued.id).await;
    assert_eq!(sent.status, "sent");
    assert_eq!(sent.message_id, Some(format!("memory-{}", queued.id)));
    assert_eq!((sent.error_code.clone(), sent.attempts), (None, 1));
    assert!(sent.sent_at.is_some());
    let envelopes = access_point.sent();
    assert_eq!(envelopes.len(), 1);
    let envelope = &envelopes[0];
    let sql = "SELECT ubl FROM peppol_transmissions WHERE id = $1";
    let stored: String = sqlx::query_scalar(sql)
        .bind(queued.id)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(envelope.ubl, stored);
    assert_eq!(envelope.ubl, einvoice::to_ubl(&document).unwrap().xml);
    assert!(!envelope.ubl.contains("11111111"));
    assert_eq!(envelope.transmission_id, queued.id);
    assert_eq!(
        envelope.sender.to_string(),
        "iso6523-actorid-upis::0106:12345678"
    );
    assert_eq!(envelope.receiver, receiver());
    assert_eq!(envelope.document_type, INVOICE_DOCUMENT_TYPE);
    assert_eq!(envelope.process, BILLING_PROCESS);
    assert_eq!(w.events(queued.id).await, [row(1, "sent", None)]);
    assert_eq!(w.delivery().await, ("delivered".into(), 0, None));
    let sql = "SELECT count(*) FROM audit_log WHERE command LIKE 'peppol.%'";
    let audits: i64 = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(audits, 1);
    w.drop().await;
}

#[tokio::test]
async fn r6_an_unregistered_receiver_ends_without_retry() {
    let w = World::new().await;
    let (_, queued) = w.queued().await;
    let report = w.tick(Arc::new(MemoryAccessPoint::new())).await;
    assert_eq!(report.delivered, 1);
    let ended = w.state(queued.id).await;
    assert_eq!(ended.status, "not_registered");
    assert_eq!(
        ended.error_code.as_deref(),
        Some(NOT_REGISTERED_CODE.as_str())
    );
    assert_eq!(
        (ended.attempts, ended.message_id, ended.sent_at),
        (1, None, None)
    );
    let expected = [row(1, "not_registered", Some("peppol_not_registered"))];
    assert_eq!(w.events(queued.id).await, expected);
    w.drop().await;
}

#[tokio::test]
async fn r6_an_unsupported_document_type_fails() {
    let w = World::new().await;
    let (_, queued) = w.queued().await;
    let access_point = memory(&[CREDIT_NOTE_DOCUMENT_TYPE]);
    w.tick(access_point.clone()).await;
    let failed = w.state(queued.id).await;
    assert_eq!(failed.status, "failed");
    assert_eq!(
        failed.error_code.as_deref(),
        Some(DOCUMENT_TYPE_UNSUPPORTED.as_str())
    );
    assert!(access_point.sent().is_empty());
    let code = Some("peppol_document_type_unsupported");
    assert_eq!(w.events(queued.id).await, [row(1, "failed", code)]);
    w.drop().await;
}

#[tokio::test]
async fn r6_retryable_errors_keep_it_queued_until_it_is_sent() {
    let w = World::new().await;
    let (_, queued) = w.queued().await;
    let access_point = memory(&both());
    access_point.fail_lookup(ApError::Retryable(AP_LOOKUP_BUSY));
    access_point.fail_send(ApError::Retryable(AP_BUSY));
    let report = w.tick(access_point.clone()).await;
    assert_eq!(report.retried, 1);
    let waiting = w.state(queued.id).await;
    assert_eq!(waiting.status, "queued");
    assert_eq!(
        (waiting.error_code.as_deref(), waiting.attempts),
        (Some("ap_lookup_busy"), 1)
    );
    let last = Some("ap_lookup_busy".to_string());
    assert_eq!(w.delivery().await, ("pending".into(), 1, last));
    w.release().await;
    assert_eq!(w.tick(access_point.clone()).await.retried, 1);
    assert_eq!(
        w.state(queued.id).await.error_code.as_deref(),
        Some("ap_busy")
    );
    w.release().await;
    assert_eq!(w.tick(access_point.clone()).await.delivered, 1);
    let sent = w.state(queued.id).await;
    assert_eq!(
        (sent.status.as_str(), sent.error_code, sent.attempts),
        ("sent", None, 3)
    );
    let expected = [
        row(1, "queued", Some("ap_lookup_busy")),
        row(2, "queued", Some("ap_busy")),
        row(3, "sent", None),
    ];
    assert_eq!(w.events(queued.id).await, expected);
    assert_eq!(access_point.sent().len(), 1);
    w.drop().await;
}

#[tokio::test]
async fn r6_permanent_errors_fail() {
    let w = World::new().await;
    let (_, queued) = w.queued().await;
    let access_point = memory(&both());
    access_point.fail_send(ApError::Permanent(AP_REJECTED));
    assert_eq!(w.tick(access_point).await.delivered, 1);
    let failed = w.state(queued.id).await;
    assert_eq!(
        (failed.status.as_str(), failed.error_code.as_deref()),
        ("failed", Some("ap_rejected"))
    );
    assert_eq!(
        w.events(queued.id).await,
        [row(1, "failed", Some("ap_rejected"))]
    );
    let (_, second) = w.queued().await;
    let lookup = memory(&both());
    lookup.fail_lookup(ApError::Permanent(AP_UNKNOWN));
    w.tick(lookup).await;
    assert_eq!(
        w.state(second.id).await.error_code.as_deref(),
        Some("ap_unknown")
    );
    let (_, third) = w.queued().await;
    w.tick(Arc::new(DisabledAccessPoint)).await;
    let disabled = w.state(third.id).await;
    assert_eq!(
        (disabled.status.as_str(), disabled.error_code.as_deref()),
        ("failed", Some("peppol_disabled"))
    );
    w.drop().await;
}

#[tokio::test]
async fn r6_only_queued_transmissions_of_the_own_tenant_are_handled() {
    let w = World::new().await;
    let (_, queued) = w.queued().await;
    let access_point = memory(&both());
    let sender = PeppolSender::new(w.db().clone(), access_point.clone());
    assert_eq!(sender.name(), HANDLER);
    assert_eq!(HANDLER, "peppol.sender");
    assert_eq!(sender.topics(), ["peppol.transmission_queued"]);
    let payload = json!({ "transmission_id": queued.id });
    assert_eq!(transmission_of(&payload), Some(queued.id));
    let foreign = w.event(w.other, payload.clone());
    assert_eq!(
        timeout(WAIT, sender.handle(&foreign)).await.unwrap(),
        Ok(())
    );
    let untouched = w.state(queued.id).await;
    assert_eq!(
        (untouched.status.as_str(), untouched.attempts),
        ("queued", 0)
    );
    let own = w.event(w.org, payload.clone());
    assert_eq!(timeout(WAIT, sender.handle(&own)).await.unwrap(), Ok(()));
    assert_eq!(timeout(WAIT, sender.handle(&own)).await.unwrap(), Ok(()));
    let sent = w.state(queued.id).await;
    assert_eq!((sent.status.as_str(), sent.attempts), ("sent", 1));
    assert_eq!(w.events(queued.id).await.len(), 1);
    assert_eq!(access_point.sent().len(), 1);
    let ghost = w.event(w.org, json!({ "transmission_id": Uuid::new_v4() }));
    assert_eq!(timeout(WAIT, sender.handle(&ghost)).await.unwrap(), Ok(()));
    let invalid = HandlerError::Permanent(PAYLOAD_INVALID.to_string());
    assert_eq!(PAYLOAD_INVALID, "peppol_payload_invalid");
    for payload in [
        json!({}),
        json!({ "transmission_id": 7 }),
        json!({ "transmission_id": "x" }),
    ] {
        let event = w.event(w.org, payload);
        assert_eq!(sender.handle(&event).await, Err(invalid.clone()));
    }
    let mut tx = w.db().tenant_tx(w.other).await.unwrap();
    let sql = "SELECT (SELECT count(*) FROM peppol_transmission_events) \
               + (SELECT count(*) FROM peppol_transmissions)";
    let seen: i64 = sqlx::query_scalar(sql).fetch_one(tx.conn()).await.unwrap();
    tx.rollback().await.unwrap();
    assert_eq!(seen, 0);
    w.drop().await;
}

#[tokio::test]
async fn e2_a_try_that_died_is_retried_and_counted() {
    let w = World::new().await;
    let (_, queued) = w.queued().await;
    let hanging = Arc::new(MemoryAccessPoint::new());
    hanging.hang_lookups();
    let sender = PeppolSender::new(w.db().clone(), hanging);
    let own = w.event(w.org, json!({ "transmission_id": queued.id }));
    let died = timeout(Duration::from_millis(500), sender.handle(&own)).await;
    assert!(died.is_err());
    let claimed = w.state(queued.id).await;
    assert_eq!((claimed.status.as_str(), claimed.attempts), ("queued", 1));
    assert!(w.events(queued.id).await.is_empty());
    let registry = Registry::new(vec![Arc::new(sender)]).unwrap();
    let leased = async {
        w.route(&registry).await;
        let settings = OutboxSettings::default();
        outbox::dispatch::claim(w.db(), &settings).await.unwrap()
    };
    assert_eq!(timeout(WAIT, leased).await.unwrap().len(), 1);
    assert_eq!(w.tick(memory(&both())).await.claimed, 0);
    w.release().await;
    assert_eq!(w.tick(memory(&both())).await.delivered, 1);
    let sent = w.state(queued.id).await;
    assert_eq!((sent.status.as_str(), sent.attempts), ("sent", 2));
    assert_eq!(w.events(queued.id).await, [row(2, "sent", None)]);
    w.drop().await;
}
