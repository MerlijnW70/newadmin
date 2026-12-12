#![cfg(test)]

use commands::idempotency::{IN_PROGRESS, current, scope};
use commands::{Batch, Command, CommandCtx, IdempotencyClaim, execute};
use db::{Db, DbError, TestDb};
use kernel::{
    Actor, ActorKind, AppError, AppResult, Code, MembershipRole, Permission, TenantId, UserId,
};
use serde::Serialize;
use serde_json::json;
use sqlx::types::Uuid;

const PROBE_CONFLICT: Code = Code::new("probe_conflict");

#[derive(Serialize)]
struct Insert {
    label: String,
}

impl Command for Insert {
    const NAME: &'static str = "probe.insert";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = i32;

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<i32> {
        let tenant = ctx.tenant();
        let sql = "INSERT INTO probes (organization_id, label) VALUES ($1, $2) RETURNING id";
        let id = sqlx::query_scalar(sql)
            .bind(tenant.as_uuid())
            .bind(&self.label)
            .fetch_one(ctx.conn())
            .await
            .map_err(DbError::from)?;
        Ok(id)
    }
}

#[derive(Serialize)]
struct Failing;

impl Command for Failing {
    const NAME: &'static str = "probe.failing";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = ();

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<()> {
        Insert {
            label: "failing".into(),
        }
        .run(ctx)
        .await?;
        Err(AppError::Conflict {
            code: PROBE_CONFLICT,
            message: "Probe failed".into(),
        })
    }
}

type Mark = (Option<String>, Option<i64>);

struct World {
    test_db: TestDb,
    tenant: TenantId,
    user: UserId,
}

async fn system(db: &Db, sql: &str) {
    let mut tx = db.system_tx().await.unwrap();
    sqlx::raw_sql(sql).execute(tx.conn()).await.unwrap();
    tx.commit().await.unwrap();
}

async fn insert_org(db: &Db, slug: &str) -> TenantId {
    let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
    let query = sqlx::query_scalar(sql).bind(slug);
    TenantId::from_uuid(query.fetch_one(db.pool()).await.unwrap())
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let db = test_db.db();
        let tenant = insert_org(db, "fictional").await;
        let sql = "INSERT INTO users (email, display_name) VALUES ('ann@example.com', 'Ann') \
                   RETURNING id";
        let user = UserId::from_uuid(sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap());
        system(
            db,
            "CREATE TABLE probes (id serial PRIMARY KEY, organization_id uuid NOT NULL, \
             label text NOT NULL); \
             GRANT SELECT, INSERT ON probes TO app_tenant; \
             GRANT USAGE ON SEQUENCE probes_id_seq TO app_tenant;",
        )
        .await;
        World {
            test_db,
            tenant,
            user,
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

    async fn claim(&self, tenant: TenantId, key: &str, committed: bool) -> IdempotencyClaim {
        let sql = "INSERT INTO idempotency_keys (tenant_id, user_id, key, fingerprint, status, \
                   locked_until, effect_committed_at) \
                   VALUES ($1, $2, $3, sha256('fictional'::bytea), 'in_progress', \
                   now() + interval '1 minute', CASE WHEN $4 THEN now() END) RETURNING id";
        let query = sqlx::query_scalar(sql)
            .bind(tenant.as_uuid())
            .bind(self.user.as_uuid())
            .bind(key)
            .bind(committed);
        IdempotencyClaim {
            id: query.fetch_one(self.db().pool()).await.unwrap(),
        }
    }

    async fn mark(&self, claim: IdempotencyClaim) -> Mark {
        let sql = "SELECT effect_committed_at::text, audit_id FROM idempotency_keys WHERE id = $1";
        let query = sqlx::query_as(sql).bind(claim.id);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn labels(&self) -> Vec<String> {
        let sql = "SELECT label FROM probes ORDER BY id";
        sqlx::query_scalar(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap()
    }

    async fn audit_ids(&self, outcome: &str) -> Vec<i64> {
        let sql = "SELECT id FROM audit_log WHERE outcome = $1 ORDER BY id";
        let query = sqlx::query_scalar(sql).bind(outcome);
        query.fetch_all(self.db().pool()).await.unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn insert(label: &str) -> Insert {
    Insert {
        label: label.into(),
    }
}

fn in_progress(error: &AppError) {
    assert_eq!(error.code(), IN_PROGRESS);
    assert_eq!(error.status_code(), 409);
}

#[tokio::test]
async fn the_claim_is_only_current_inside_its_scope() {
    let claim = IdempotencyClaim { id: Uuid::new_v4() };
    assert_eq!(current(), None);
    let seen = scope(claim, async { current() }).await;
    assert_eq!(seen, Some(claim));
    assert_eq!(current(), None);
}

#[tokio::test]
async fn r3_the_commit_marks_the_effect_with_the_last_audit_id() {
    let w = World::new().await;
    let claim = w.claim(w.tenant, "key-1", false).await;
    let other = w.claim(w.tenant, "key-2", false).await;
    scope(claim, async {
        let mut batch = w.begin().await;
        batch.run(insert("one")).await.unwrap();
        batch.run(insert("two")).await.unwrap();
        assert_eq!(w.mark(claim).await, (None, None));
        batch.commit().await.unwrap();
    })
    .await;
    let ok = w.audit_ids("ok").await;
    assert_eq!(ok.len(), 2);
    let (committed, audit_id) = w.mark(claim).await;
    assert!(committed.is_some());
    assert_eq!(audit_id, Some(ok[1]));
    assert_eq!(w.mark(other).await, (None, None));
    assert_eq!(w.labels().await, ["one", "two"]);
    w.drop().await;
}

#[tokio::test]
async fn r3_execute_marks_the_effect_of_its_single_command() {
    let w = World::new().await;
    let claim = w.claim(w.tenant, "key-1", false).await;
    let cmd = insert("one");
    let run = execute(w.db(), w.actor(), w.tenant, MembershipRole::Owner, cmd);
    scope(claim, run).await.unwrap();
    let (committed, audit_id) = w.mark(claim).await;
    assert!(committed.is_some());
    assert_eq!(audit_id, Some(w.audit_ids("ok").await[0]));
    w.drop().await;
}

#[tokio::test]
async fn r3_without_a_claim_the_commit_leaves_keys_alone() {
    let w = World::new().await;
    let claim = w.claim(w.tenant, "key-1", false).await;
    let mut batch = w.begin().await;
    batch.run(insert("one")).await.unwrap();
    batch.commit().await.unwrap();
    assert_eq!(w.mark(claim).await, (None, None));
    assert_eq!(w.labels().await, ["one"]);
    w.drop().await;
}

#[tokio::test]
async fn r3_a_rollback_leaves_the_effect_unmarked() {
    let w = World::new().await;
    let claim = w.claim(w.tenant, "key-1", false).await;
    let error = scope(claim, async {
        let cmd = Failing;
        execute(w.db(), w.actor(), w.tenant, MembershipRole::Owner, cmd).await
    })
    .await
    .unwrap_err();
    assert_eq!(error.code(), "probe_conflict");
    scope(claim, async {
        let mut batch = w.begin().await;
        batch.run(insert("dropped")).await.unwrap();
        let input = json!({ "label": "dropped" });
        batch.fail("probe.insert", &input, &error).await;
    })
    .await;
    assert_eq!(w.mark(claim).await, (None, None));
    assert!(w.labels().await.is_empty());
    assert!(w.audit_ids("ok").await.is_empty());
    w.drop().await;
}

#[tokio::test]
async fn r3_a_concurrent_takeover_makes_the_later_commit_fail() {
    let w = World::new().await;
    let claim = w.claim(w.tenant, "key-1", false).await;
    let error = scope(claim, async {
        let mut first = w.begin().await;
        first.run(insert("first")).await.unwrap();
        let mut second = w.begin().await;
        second.run(insert("second")).await.unwrap();
        second.commit().await.unwrap();
        first.commit().await.unwrap_err()
    })
    .await;
    in_progress(&error);
    assert_eq!(w.labels().await, ["second"]);
    let ok = w.audit_ids("ok").await;
    assert_eq!(ok.len(), 1);
    assert_eq!(w.mark(claim).await.1, Some(ok[0]));
    w.drop().await;
}

#[tokio::test]
async fn r3_an_already_committed_claim_rolls_the_batch_back() {
    let w = World::new().await;
    let claim = w.claim(w.tenant, "key-1", true).await;
    let before = w.mark(claim).await;
    let error = scope(claim, async {
        let mut batch = w.begin().await;
        batch.run(insert("late")).await.unwrap();
        batch.commit().await.unwrap_err()
    })
    .await;
    in_progress(&error);
    assert_eq!(w.mark(claim).await, before);
    assert!(w.labels().await.is_empty());
    assert!(w.audit_ids("ok").await.is_empty());
    w.drop().await;
}

#[tokio::test]
async fn r3_the_mark_runs_in_the_tenant_transaction() {
    let w = World::new().await;
    let elsewhere = insert_org(w.db(), "elsewhere").await;
    let claim = w.claim(elsewhere, "key-1", false).await;
    let error = scope(claim, async {
        let mut batch = w.begin().await;
        batch.run(insert("one")).await.unwrap();
        batch.commit().await.unwrap_err()
    })
    .await;
    in_progress(&error);
    assert_eq!(w.mark(claim).await, (None, None));
    assert!(w.labels().await.is_empty());
    w.drop().await;
}
