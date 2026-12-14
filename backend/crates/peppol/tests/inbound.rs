#![cfg(test)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use db::{Db, TestDb};
use inbox::store::sha256;
use kernel::TenantId;
use peppol::inbound::{DEFERRED, DUPLICATE, STORED, handle};
use peppol::routing::{RECEIVER_AMBIGUOUS, RECEIVER_UNKNOWN, UNREADABLE};
use peppol::{
    AccessPoint, ApError, ApFuture, Envelope, Handled, InboundMessage, MemoryAccessPoint, Outcome,
    ParticipantId, Reachability, Receipt, poll_once,
};
use tokio::time::timeout;
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(30);
const INVOICE_XML: &str = include_str!("../../inbox/tests/fixtures/supplier-invoice.xml");
const CREDIT_XML: &str = include_str!("../../inbox/tests/fixtures/supplier-credit-note.xml");

type Unroutable = (String, Option<String>, Option<String>, String, Vec<u8>);

struct World {
    test_db: TestDb,
    alpha: TenantId,
    beta: TenantId,
    memory: Arc<MemoryAccessPoint>,
}

fn message(id: &str, ubl: &str) -> InboundMessage {
    InboundMessage {
        message_id: id.into(),
        ubl: ubl.into(),
    }
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let sql = "INSERT INTO organizations (name, slug, coc_number, vat_number) \
                   VALUES ($1, $1, $2, $3) RETURNING id";
        let mut ids = Vec::new();
        for (slug, coc, vat) in [
            ("alpha", "12345678", "nl123456789b01"),
            ("beta", "87654321", "NL987654321B01"),
        ] {
            let id: Uuid = sqlx::query_scalar(sql)
                .bind(slug)
                .bind(coc)
                .bind(vat)
                .fetch_one(test_db.db().pool())
                .await
                .unwrap();
            ids.push(TenantId::from_uuid(id));
        }
        World {
            test_db,
            alpha: ids[0],
            beta: ids[1],
            memory: Arc::new(MemoryAccessPoint::new()),
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn poll(&self, access_point: &dyn AccessPoint, limit: usize) -> Vec<Handled> {
        let polled = timeout(WAIT, poll_once(self.db(), access_point, limit)).await;
        polled.unwrap().unwrap()
    }

    async fn poll_memory(&self) -> Vec<Handled> {
        self.poll(self.memory.as_ref(), 10).await
    }

    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    async fn inbox_rows(&self) -> Vec<(Uuid, String, String, Option<String>)> {
        let sql = "SELECT tenant_id, external_id, status, error_code FROM inbox_documents \
                   ORDER BY received_at, id";
        sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap()
    }

    async fn unroutable(&self) -> Vec<Unroutable> {
        let sql = "SELECT message_id, receiver_scheme, receiver_value, reason, raw_sha256 \
                   FROM peppol_unroutable ORDER BY at, message_id";
        sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn handled(message_id: &str, outcome: Outcome, acked: bool) -> Handled {
    Handled {
        message_id: message_id.into(),
        outcome,
        acked,
    }
}

fn stored_id(handled: &Handled) -> Uuid {
    match handled.outcome {
        Outcome::Stored { inbox_id, .. } => inbox_id,
        ref other => panic!("expected Outcome::Stored, got {other:?}"),
    }
}

#[test]
fn r6_codes_and_labels_are_fixed() {
    let codes = [UNREADABLE, RECEIVER_UNKNOWN, RECEIVER_AMBIGUOUS];
    let expected = [
        "inbox_unreadable",
        "peppol_receiver_unknown",
        "peppol_receiver_ambiguous",
    ];
    assert_eq!(codes, expected);
    assert_eq!(
        [STORED, DUPLICATE, DEFERRED],
        ["stored", "duplicate", "deferred"]
    );
    let tenant = TenantId::from_uuid(Uuid::nil());
    let stored = Outcome::Stored {
        tenant,
        inbox_id: Uuid::nil(),
    };
    assert_eq!(stored.label(), STORED);
    assert_eq!(Outcome::Duplicate { tenant }.label(), DUPLICATE);
    assert_eq!(
        Outcome::Unroutable(RECEIVER_UNKNOWN).label(),
        RECEIVER_UNKNOWN.as_str()
    );
    assert_eq!(Outcome::Deferred.label(), DEFERRED);
}

#[tokio::test]
async fn r6_routing_by_kvk_stores_and_acks() {
    let world = World::new().await;
    world.memory.receive(message("kvk.xml", INVOICE_XML));
    let done = world.poll_memory().await;
    let id = stored_id(&done[0]);
    let outcome = Outcome::Stored {
        tenant: world.alpha,
        inbox_id: id,
    };
    assert_eq!(done, [handled("kvk.xml", outcome, true)]);
    assert_eq!(world.memory.acked(), ["kvk.xml"]);
    assert_eq!(world.memory.pending(), Vec::new());
    let row = (
        world.alpha.as_uuid(),
        "kvk.xml".into(),
        "received".into(),
        None,
    );
    assert_eq!(world.inbox_rows().await, [row]);
    let sql = "SELECT count(*) FROM outbox_events WHERE topic = 'inbox.document_received'";
    assert_eq!(world.count(sql).await, 1);
    let failures = "SELECT count(*) FROM inbox_documents WHERE check_failures = '{}'";
    assert_eq!(world.count(failures).await, 1);
    world.drop().await;
}

#[tokio::test]
async fn r6_routing_by_vat_ignores_case() {
    let world = World::new().await;
    world.memory.receive(message("vat.xml", CREDIT_XML));
    let done = world.poll_memory().await;
    assert_eq!(
        done[0].outcome,
        Outcome::Stored {
            tenant: world.alpha,
            inbox_id: stored_id(&done[0]),
        }
    );
    let sql = "SELECT count(*) FROM inbox_documents WHERE kind = 'credit_note' \
               AND payable_cents = 30311";
    assert_eq!(world.count(sql).await, 1);
    world.drop().await;
}

#[tokio::test]
async fn r6_e2_unknown_receivers_are_recorded_and_acked() {
    let world = World::new().await;
    let stranger = INVOICE_XML.replacen(
        "<cbc:EndpointID schemeID=\"0106\">12345678</cbc:EndpointID>",
        "<cbc:EndpointID schemeID=\"0106\">11111111</cbc:EndpointID>",
        1,
    );
    let wrong_scheme = INVOICE_XML.replacen(
        "<cbc:EndpointID schemeID=\"0106\">12345678</cbc:EndpointID>",
        "<cbc:EndpointID schemeID=\"9944\">12345678</cbc:EndpointID>",
        1,
    );
    world.memory.receive(message("stranger.xml", &stranger));
    world.memory.receive(message("scheme.xml", &wrong_scheme));
    let done = world.poll_memory().await;
    let unknown = Outcome::Unroutable(RECEIVER_UNKNOWN);
    let expected = [
        handled("stranger.xml", unknown.clone(), true),
        handled("scheme.xml", unknown, true),
    ];
    assert_eq!(done, expected);
    let recorded = world.unroutable().await;
    let mut ids: Vec<&str> = recorded.iter().map(|row| row.0.as_str()).collect();
    ids.sort();
    assert_eq!(ids, ["scheme.xml", "stranger.xml"]);
    let first = recorded.iter().find(|row| row.0 == "stranger.xml").unwrap();
    let expected = (
        "stranger.xml".to_string(),
        Some("0106".to_string()),
        Some("11111111".to_string()),
        RECEIVER_UNKNOWN.to_string(),
        sha256(&stranger),
    );
    assert_eq!(first, &expected);
    assert_eq!(world.inbox_rows().await, Vec::new());
    world.drop().await;
}

#[tokio::test]
async fn r6_ambiguous_receivers_are_recorded_and_acked() {
    let world = World::new().await;
    let sql = "UPDATE organizations SET coc_number = '12345678' WHERE id = $1";
    sqlx::query(sql)
        .bind(world.beta.as_uuid())
        .execute(world.db().pool())
        .await
        .unwrap();
    world.memory.receive(message("twice.xml", INVOICE_XML));
    let done = world.poll_memory().await;
    let ambiguous = Outcome::Unroutable(RECEIVER_AMBIGUOUS);
    assert_eq!(done, [handled("twice.xml", ambiguous, true)]);
    assert_eq!(world.unroutable().await[0].3, RECEIVER_AMBIGUOUS.as_str());
    assert_eq!(world.inbox_rows().await, Vec::new());
    world.drop().await;
}

#[tokio::test]
async fn r6_unreadable_input_is_unroutable() {
    let world = World::new().await;
    let bomb = "<!DOCTYPE x [<!ENTITY a \"a\">]><Invoice>&a;</Invoice>";
    world.memory.receive(message("bomb.xml", bomb));
    let done = world.poll_memory().await;
    assert_eq!(
        done,
        [handled("bomb.xml", Outcome::Unroutable(UNREADABLE), true)]
    );
    let row = (
        "bomb.xml".into(),
        None,
        None,
        UNREADABLE.to_string(),
        sha256(bomb),
    );
    assert_eq!(world.unroutable().await, [row]);
    world.drop().await;
}

#[tokio::test]
async fn r6_reading_failures_after_routing_are_stored_as_invalid() {
    let world = World::new().await;
    let broken = INVOICE_XML.replacen(
        ">303.11</cbc:PayableAmount>",
        ">303.111</cbc:PayableAmount>",
        1,
    );
    world.memory.receive(message("broken.xml", &broken));
    let done = world.poll_memory().await;
    stored_id(&done[0]);
    let row = (
        world.alpha.as_uuid(),
        "broken.xml".to_string(),
        "invalid".to_string(),
        Some("inbox_amount_invalid".to_string()),
    );
    assert_eq!(world.inbox_rows().await, [row]);
    world.drop().await;
}

#[tokio::test]
async fn r6_e3_duplicate_delivery_stays_single_but_new_ids_are_stored() {
    let world = World::new().await;
    world.memory.receive(message("one.xml", INVOICE_XML));
    world.poll_memory().await;
    world.memory.receive(message("one.xml", INVOICE_XML));
    world.memory.receive(message("two.xml", INVOICE_XML));
    let done = world.poll_memory().await;
    let duplicate = Outcome::Duplicate {
        tenant: world.alpha,
    };
    assert_eq!(done[0], handled("one.xml", duplicate, true));
    stored_id(&done[1]);
    assert_eq!(world.inbox_rows().await.len(), 2);
    let sql = "SELECT count(*) FROM outbox_events";
    assert_eq!(world.count(sql).await, 2);
    assert_eq!(world.memory.acked(), ["one.xml", "one.xml", "two.xml"]);
    world.drop().await;
}

struct Probe {
    inner: MemoryAccessPoint,
    db: Db,
    seen: Mutex<Vec<i64>>,
}

impl Probe {
    async fn committed(&self, message_id: &str) -> Result<(), ApError> {
        let sql = "SELECT count(*) FROM inbox_documents WHERE external_id = $1";
        let count: i64 = sqlx::query_scalar(sql)
            .bind(message_id)
            .fetch_one(self.db.pool())
            .await
            .unwrap();
        self.seen.lock().unwrap().push(count);
        self.inner.ack(message_id).await
    }
}

impl AccessPoint for Probe {
    fn lookup<'a>(&'a self, participant: &'a ParticipantId) -> ApFuture<'a, Reachability> {
        self.inner.lookup(participant)
    }

    fn send<'a>(&'a self, envelope: &'a Envelope) -> ApFuture<'a, Receipt> {
        self.inner.send(envelope)
    }

    fn fetch_inbound(&self, limit: usize) -> ApFuture<'_, Vec<InboundMessage>> {
        self.inner.fetch_inbound(limit)
    }

    fn ack<'a>(&'a self, message_id: &'a str) -> ApFuture<'a, ()> {
        Box::pin(self.committed(message_id))
    }
}

#[tokio::test]
async fn r6_the_ack_comes_after_the_commit() {
    let world = World::new().await;
    let probe = Probe {
        inner: MemoryAccessPoint::new(),
        db: world.db().clone(),
        seen: Mutex::new(Vec::new()),
    };
    probe.inner.receive(message("probe.xml", INVOICE_XML));
    let done = world.poll(&probe, 10).await;
    assert!(done[0].acked);
    assert_eq!(*probe.seen.lock().unwrap(), [1]);
    world.drop().await;
}

#[tokio::test]
async fn r6_an_ack_failure_is_refetched_and_stays_single() {
    let world = World::new().await;
    world.memory.receive(message("retry.xml", INVOICE_XML));
    world
        .memory
        .receive(message("lost.xml", "<!DOCTYPE x><x/>"));
    world
        .memory
        .fail_ack(ApError::Retryable(peppol::file_ap::FILE_IO_FAILED));
    world
        .memory
        .fail_ack(ApError::Retryable(peppol::file_ap::FILE_IO_FAILED));
    let first = world.poll_memory().await;
    assert!(!first[0].acked && !first[1].acked, "{first:?}");
    assert_eq!(world.memory.pending().len(), 2);
    let second = world.poll_memory().await;
    let duplicate = Outcome::Duplicate {
        tenant: world.alpha,
    };
    let unreadable = Outcome::Unroutable(UNREADABLE);
    let expected = [
        handled("retry.xml", duplicate, true),
        handled("lost.xml", unreadable, true),
    ];
    assert_eq!(second, expected);
    assert_eq!(world.inbox_rows().await.len(), 1);
    assert_eq!(world.unroutable().await.len(), 1);
    assert_eq!(world.count("SELECT count(*) FROM outbox_events").await, 1);
    world.drop().await;
}

#[tokio::test]
async fn r6_a_retryable_fetch_ends_the_round() {
    let world = World::new().await;
    world.memory.receive(message("later.xml", INVOICE_XML));
    let failure = ApError::Retryable(peppol::file_ap::FILE_IO_FAILED);
    world.memory.fail_fetch(failure.clone());
    let polled = poll_once(world.db(), world.memory.as_ref(), 10);
    assert_eq!(timeout(WAIT, polled).await.unwrap(), Err(failure));
    assert_eq!(world.memory.acked(), Vec::<String>::new());
    assert_eq!(world.inbox_rows().await, Vec::new());
    let done = world.poll_memory().await;
    assert_eq!(done.len(), 1);
    assert_eq!(world.memory.acked(), ["later.xml"]);
    world.drop().await;
}

#[tokio::test]
async fn r6_the_limit_bounds_a_round() {
    let world = World::new().await;
    for id in ["a.xml", "b.xml", "c.xml"] {
        world.memory.receive(message(id, "<!DOCTYPE x>"));
    }
    let done = world.poll(world.memory.as_ref(), 2).await;
    let ids: Vec<&str> = done.iter().map(|one| one.message_id.as_str()).collect();
    assert_eq!(ids, ["a.xml", "b.xml"]);
    assert_eq!(world.memory.pending(), [message("c.xml", "<!DOCTYPE x>")]);
    world.drop().await;
}

#[tokio::test]
async fn r6_database_failures_defer_without_ack() {
    let world = World::new().await;
    let pool = world.db().pool();
    let away = "ALTER TABLE inbox_documents RENAME TO inbox_documents_away";
    sqlx::query(away).execute(pool).await.unwrap();
    world.memory.receive(message("stuck.xml", INVOICE_XML));
    let done = world.poll_memory().await;
    assert_eq!(done, [handled("stuck.xml", Outcome::Deferred, false)]);
    assert_eq!(world.memory.pending().len(), 1);
    let back = "ALTER TABLE inbox_documents_away RENAME TO inbox_documents";
    sqlx::query(back).execute(pool).await.unwrap();
    let unrouted = "ALTER TABLE peppol_unroutable RENAME TO peppol_unroutable_away";
    sqlx::query(unrouted).execute(pool).await.unwrap();
    let lost = message("lost.xml", "<!DOCTYPE x>");
    assert!(handle(world.db(), &lost).await.is_err());
    let stranger = INVOICE_XML.replacen(
        ">12345678</cbc:EndpointID>",
        ">11111111</cbc:EndpointID>",
        1,
    );
    assert!(
        handle(world.db(), &message("s.xml", &stranger))
            .await
            .is_err()
    );
    let organizations = "ALTER TABLE organizations RENAME TO organizations_away";
    sqlx::query(organizations).execute(pool).await.unwrap();
    assert!(
        handle(world.db(), &message("o.xml", INVOICE_XML))
            .await
            .is_err()
    );
    let restore = "ALTER TABLE organizations_away RENAME TO organizations";
    sqlx::query(restore).execute(pool).await.unwrap();
    world.drop().await;
}
