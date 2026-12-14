#![cfg(test)]

use commands::{
    AuditRecord, AuditTrail, Batch, Command, CommandCtx, DomainEvent, Outcome, SubjectType,
    execute, record_with,
};
use db::{Db, DbError, TestDb};
use kernel::{
    Actor, ActorKind, AppError, AppResult, Code, MembershipRole, Permission, TenantId, UserId,
};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::types::Uuid;

const PROBE_CONFLICT: Code = Code::new("probe_conflict");

#[derive(Serialize)]
struct Emit {
    label: String,
}

impl Command for Emit {
    const NAME: &'static str = "probe.emit";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = i32;

    fn events(output: &i32) -> Vec<DomainEvent> {
        (0..2)
            .map(|index| DomainEvent {
                topic: "probe.emitted",
                subject: Some((
                    SubjectType::Client,
                    Uuid::from_u128(u128::try_from(*output).unwrap()),
                )),
                payload: json!({ "probe_id": output, "index": index }),
            })
            .collect()
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<i32> {
        insert(ctx, &self.label).await
    }
}

#[derive(Serialize)]
struct Silent {
    label: String,
}

impl Command for Silent {
    const NAME: &'static str = "probe.silent";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = i32;

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<i32> {
        insert(ctx, &self.label).await
    }
}

#[derive(Serialize)]
struct Failing;

impl Command for Failing {
    const NAME: &'static str = "probe.failing";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = ();

    fn events(_output: &()) -> Vec<DomainEvent> {
        vec![DomainEvent {
            topic: "probe.failed",
            subject: None,
            payload: json!({}),
        }]
    }

    async fn run(self, _ctx: &mut CommandCtx<'_>) -> AppResult<()> {
        Err(AppError::Conflict {
            code: PROBE_CONFLICT,
            message: "Probe failed".into(),
        })
    }
}

async fn insert(ctx: &mut CommandCtx<'_>, label: &str) -> AppResult<i32> {
    let tenant = ctx.tenant();
    let sql = "INSERT INTO probes (organization_id, label) VALUES ($1, $2) RETURNING id";
    let id = sqlx::query_scalar(sql)
        .bind(tenant.as_uuid())
        .bind(label)
        .fetch_one(ctx.conn())
        .await
        .map_err(DbError::from)?;
    Ok(id)
}

type EventRow = (
    Uuid,
    String,
    Option<String>,
    Option<Uuid>,
    Value,
    Option<i64>,
    bool,
);

struct World {
    test_db: TestDb,
    tenant: TenantId,
    other: TenantId,
    user: UserId,
}

async fn organization(db: &Db, slug: &str) -> TenantId {
    let sql = "INSERT INTO organizations (name, slug) VALUES ('Fictional Co', $1) RETURNING id";
    let id = sqlx::query_scalar(sql)
        .bind(slug)
        .fetch_one(db.pool())
        .await
        .unwrap();
    TenantId::from_uuid(id)
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let tenant = organization(test_db.db(), "fictional").await;
        let other = organization(test_db.db(), "elsewhere").await;
        let sql = "INSERT INTO users (email, display_name) VALUES ('ann@example.com', 'Ann') \
                   RETURNING id";
        let user = sqlx::query_scalar(sql)
            .fetch_one(test_db.db().pool())
            .await
            .unwrap();
        sqlx::raw_sql(
            "CREATE TABLE probes (id serial PRIMARY KEY, organization_id uuid NOT NULL, \
             label text NOT NULL); \
             GRANT SELECT, INSERT ON probes TO app_tenant; \
             GRANT USAGE ON SEQUENCE probes_id_seq TO app_tenant;",
        )
        .execute(test_db.db().pool())
        .await
        .unwrap();
        World {
            test_db,
            tenant,
            other,
            user: UserId::from_uuid(user),
        }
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

    async fn begin(&self) -> Batch<'_> {
        Batch::begin(self.db(), self.actor(), self.tenant, MembershipRole::Owner)
            .await
            .unwrap()
    }

    async fn events(&self) -> Vec<EventRow> {
        let sql = "SELECT tenant_id, topic, subject_type, subject_id, payload, audit_id, \
                   routed_at IS NULL FROM outbox_events ORDER BY payload->>'index'";
        sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap()
    }

    async fn audit_ids(&self, command: &str) -> Vec<i64> {
        let sql = "SELECT id FROM audit_log WHERE command = $1 AND outcome = 'ok' ORDER BY id";
        sqlx::query_scalar(sql)
            .bind(command)
            .fetch_all(self.db().pool())
            .await
            .unwrap()
    }

    async fn count(&self, table: &str) -> i64 {
        sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn emit(label: &str) -> Emit {
    Emit {
        label: label.into(),
    }
}

#[tokio::test]
async fn r2_events_are_written_with_their_audit_row() {
    let w = World::new().await;
    let actor = w.actor();
    let id = execute(w.db(), actor, w.tenant, MembershipRole::Owner, emit("one"))
        .await
        .unwrap();
    let audit = w.audit_ids("probe.emit").await;
    assert_eq!(audit.len(), 1);
    let subject = Uuid::from_u128(u128::try_from(id).unwrap());
    let expected: Vec<EventRow> = (0..2)
        .map(|index| {
            (
                w.tenant.as_uuid(),
                "probe.emitted".to_string(),
                Some("client".to_string()),
                Some(subject),
                json!({ "probe_id": id, "index": index }),
                Some(audit[0]),
                true,
            )
        })
        .collect();
    assert_eq!(w.events().await, expected);
    w.drop().await;
}

#[tokio::test]
async fn r2_each_command_in_a_batch_links_its_own_audit_row() {
    let w = World::new().await;
    let mut batch = w.begin().await;
    batch.run(Silent { label: "a".into() }).await.unwrap();
    batch.run(emit("b")).await.unwrap();
    batch.run(Silent { label: "c".into() }).await.unwrap();
    batch.commit().await.unwrap();
    let audit = w.audit_ids("probe.emit").await;
    let linked: Vec<Option<i64>> = w.events().await.into_iter().map(|row| row.5).collect();
    assert_eq!(linked, [Some(audit[0]), Some(audit[0])]);
    w.drop().await;
}

#[tokio::test]
async fn e1_a_rollback_leaves_no_event() {
    let w = World::new().await;
    let mut batch = w.begin().await;
    batch.run(emit("one")).await.unwrap();
    let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox_events")
        .fetch_one(batch.conn())
        .await
        .unwrap();
    assert_eq!(queued, 2);
    let error = batch.run(Failing).await.unwrap_err();
    batch.fail(Failing::NAME, &json!({}), &error).await;
    assert_eq!(w.count("outbox_events").await, 0);
    assert_eq!(w.count("probes").await, 0);
    assert_eq!(w.audit_ids("probe.emit").await, Vec::<i64>::new());
    w.drop().await;
}

#[tokio::test]
async fn e1_a_failed_command_writes_no_event() {
    let w = World::new().await;
    let actor = w.actor();
    let result = execute(w.db(), actor, w.tenant, MembershipRole::Owner, Failing).await;
    assert_eq!(result.unwrap_err().code(), "probe_conflict");
    assert_eq!(w.count("outbox_events").await, 0);
    w.drop().await;
}

#[tokio::test]
async fn e1_events_and_the_change_become_visible_together() {
    let w = World::new().await;
    let mut batch = w.begin().await;
    batch.run(emit("one")).await.unwrap();
    assert_eq!(
        (w.count("outbox_events").await, w.count("probes").await),
        (0, 0)
    );
    batch.commit().await.unwrap();
    assert_eq!(
        (w.count("outbox_events").await, w.count("probes").await),
        (2, 1)
    );
    w.drop().await;
}

#[tokio::test]
async fn r2_a_command_without_events_writes_none() {
    let w = World::new().await;
    let actor = w.actor();
    let command = Silent { label: "x".into() };
    execute(w.db(), actor, w.tenant, MembershipRole::Owner, command)
        .await
        .unwrap();
    assert_eq!(w.audit_ids("probe.silent").await.len(), 1);
    assert_eq!(w.count("outbox_events").await, 0);
    w.drop().await;
}

#[tokio::test]
async fn r1_tenants_read_only_their_own_events() {
    let w = World::new().await;
    let actor = w.actor();
    execute(w.db(), actor, w.tenant, MembershipRole::Owner, emit("one"))
        .await
        .unwrap();
    for (tenant, seen) in [(w.tenant, 2), (w.other, 0)] {
        let mut tx = w.db().tenant_tx(tenant).await.unwrap();
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox_events")
            .fetch_one(tx.conn())
            .await
            .unwrap();
        assert_eq!(count, seen);
        tx.commit().await.unwrap();
    }
    let mut tx = w.db().tenant_tx(w.other).await.unwrap();
    let foreign = sqlx::query(
        "INSERT INTO outbox_events (tenant_id, topic, payload) VALUES ($1, 'probe.x', '{}')",
    )
    .bind(w.tenant.as_uuid())
    .execute(tx.conn())
    .await;
    assert!(foreign.is_err());
    tx.rollback().await.unwrap();
    w.drop().await;
}

#[tokio::test]
async fn r1_topics_must_be_lowercase_and_dotted() {
    let w = World::new().await;
    for (topic, accepted) in [
        ("document.issued", true),
        ("bank.statement_imported", true),
        ("Document.issued", false),
        ("document", false),
        ("document.", false),
        (".issued", false),
        ("document issued", false),
    ] {
        let mut tx = w.db().tenant_tx(w.tenant).await.unwrap();
        let result = sqlx::query(
            "INSERT INTO outbox_events (tenant_id, topic, payload) VALUES ($1, $2, '{}')",
        )
        .bind(w.tenant.as_uuid())
        .bind(topic)
        .execute(tx.conn())
        .await;
        assert_eq!(result.is_ok(), accepted, "{topic}");
        tx.rollback().await.unwrap();
    }
    w.drop().await;
}

#[tokio::test]
async fn r2_record_with_returns_the_inserted_audit_id() {
    let w = World::new().await;
    let input = json!({ "label": "x" });
    let entry = AuditRecord {
        tenant: w.tenant,
        actor: w.actor(),
        command: "probe.direct",
        outcome: Outcome::Ok,
        error_code: None,
        input: &input,
    };
    let mut tx = w.db().tenant_tx(w.tenant).await.unwrap();
    let trail = AuditTrail::default();
    let first = record_with(tx.conn(), &entry, &trail).await.unwrap();
    let second = record_with(tx.conn(), &entry, &trail).await.unwrap();
    tx.commit().await.unwrap();
    assert_ne!(first, second);
    assert_eq!(w.audit_ids("probe.direct").await, [first, second]);
    w.drop().await;
}
