#![cfg(test)]

use commands::batch::PERMISSION_DENIED;
use commands::{Batch, Command, CommandCtx};
use db::{Db, DbError, TestDb};
use kernel::{
    Actor, ActorKind, AppError, AppResult, Code, MembershipRole, Permission, TenantId, UserId,
};
use serde::Serialize;
use serde_json::{Value, json};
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

    fn audit_output(output: &i32) -> Option<Value> {
        Some(json!({ "id": output }))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<i32> {
        insert(ctx, &self.label).await
    }
}

#[derive(Serialize)]
struct Plain {
    label: String,
}

impl Command for Plain {
    const NAME: &'static str = "probe.plain";
    const PERMISSION: Permission = Permission::ClientsRead;
    type Output = i32;

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<i32> {
        insert(ctx, &self.label).await
    }
}

#[derive(Serialize)]
struct Failing {
    label: String,
}

impl Command for Failing {
    const NAME: &'static str = "probe.failing";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = ();

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<()> {
        insert(ctx, &self.label).await?;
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

type Audit<I> = (
    Uuid,
    Option<Uuid>,
    String,
    String,
    String,
    Option<String>,
    I,
);
type Row = Audit<Value>;

struct World {
    test_db: TestDb,
    tenant: TenantId,
    user: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Fictional Co', 'fictional') \
                   RETURNING id";
        let tenant = TenantId::from_uuid(sqlx::query_scalar(sql).fetch_one(pool).await.unwrap());
        let sql = "INSERT INTO users (email, display_name) VALUES ('ann@example.test', 'Ann') \
                   RETURNING id";
        let user = UserId::from_uuid(sqlx::query_scalar(sql).fetch_one(pool).await.unwrap());
        let mut tx = test_db.db().system_tx().await.unwrap();
        sqlx::raw_sql(
            "CREATE TABLE probes (id serial PRIMARY KEY, organization_id uuid NOT NULL, \
             label text NOT NULL); \
             GRANT SELECT, INSERT ON probes TO app_tenant; \
             GRANT USAGE ON SEQUENCE probes_id_seq TO app_tenant;",
        )
        .execute(tx.conn())
        .await
        .unwrap();
        tx.commit().await.unwrap();
        World {
            test_db,
            tenant,
            user,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn begin(&self, role: MembershipRole) -> Batch<'_> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Ai,
        };
        Batch::begin(self.db(), actor, self.tenant, role)
            .await
            .unwrap()
    }

    async fn labels(&self) -> Vec<String> {
        let sql = "SELECT label FROM probes ORDER BY id";
        sqlx::query_scalar(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap()
    }

    async fn audit(&self) -> Vec<Row> {
        let sql = "SELECT organization_id, actor_user_id, actor_kind, command, outcome, \
                   error_code, input::text FROM audit_log ORDER BY id";
        let rows: Vec<Audit<String>> = sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap();
        rows.into_iter()
            .map(|(t, u, k, c, o, e, i)| (t, u, k, c, o, e, serde_json::from_str(&i).unwrap()))
            .collect()
    }

    fn row(&self, command: &str, outcome: &str, code: Option<&str>, input: Value) -> Row {
        (
            self.tenant.as_uuid(),
            Some(self.user.as_uuid()),
            "ai".into(),
            command.into(),
            outcome.into(),
            code.map(String::from),
            input,
        )
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

#[tokio::test]
async fn two_commands_in_one_batch_commit_together_with_two_ok_rows() {
    let w = World::new().await;
    let mut batch = w.begin(MembershipRole::Member).await;
    let first = batch
        .run(Insert {
            label: "one".into(),
        })
        .await
        .unwrap();
    let second = batch
        .run(Plain {
            label: "two".into(),
        })
        .await
        .unwrap();
    let seen: i64 = sqlx::query_scalar("SELECT count(*) FROM probes")
        .fetch_one(batch.conn())
        .await
        .unwrap();
    assert_eq!(seen, 2);
    assert!(w.labels().await.is_empty());
    assert!(w.audit().await.is_empty());
    batch.commit().await.unwrap();
    assert_eq!(second, first + 1);
    assert_eq!(w.labels().await, ["one", "two"]);
    let ok_insert = json!({ "input": { "label": "one" }, "output": { "id": first } });
    let expected = vec![
        w.row("probe.insert", "ok", None, ok_insert),
        w.row("probe.plain", "ok", None, json!({ "label": "two" })),
    ];
    assert_eq!(w.audit().await, expected);
    w.drop().await;
}

#[tokio::test]
async fn a_failing_second_command_leaves_nothing_but_one_error_row() {
    let w = World::new().await;
    let mut batch = w.begin(MembershipRole::Member).await;
    batch
        .run(Insert {
            label: "one".into(),
        })
        .await
        .unwrap();
    let error = batch
        .run(Failing {
            label: "two".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.code(), "probe_conflict");
    let input = json!({ "label": "two", "given": true });
    batch.fail("probe.failing", &input, &error).await;
    assert!(w.labels().await.is_empty());
    let expected = vec![w.row("probe.failing", "error", Some("probe_conflict"), input)];
    assert_eq!(w.audit().await, expected);
    w.drop().await;
}

#[tokio::test]
async fn a_permission_refusal_in_a_batch_gives_a_denied_row_and_no_change() {
    let w = World::new().await;
    let mut batch = w.begin(MembershipRole::ReadOnly).await;
    batch
        .run(Plain {
            label: "read".into(),
        })
        .await
        .unwrap();
    let error = batch.run(Insert { label: "no".into() }).await.unwrap_err();
    assert_eq!(
        error,
        AppError::Denied {
            code: PERMISSION_DENIED
        }
    );
    let input = json!({ "label": "no" });
    batch.fail("probe.insert", &input, &error).await;
    assert!(w.labels().await.is_empty());
    assert_eq!(
        w.audit().await,
        vec![w.row("probe.insert", "denied", None, input)]
    );
    w.drop().await;
}

#[tokio::test]
async fn a_failed_audit_write_is_not_returned_from_fail() {
    let w = World::new().await;
    let actor = Actor {
        user_id: w.user,
        kind: ActorKind::Ai,
    };
    let missing = TenantId::new();
    let mut batch = Batch::begin(w.db(), actor, missing, MembershipRole::Owner)
        .await
        .unwrap();
    let error = batch.run(Plain { label: "x".into() }).await.unwrap_err();
    assert_eq!(error.code(), "internal");
    batch.fail("probe.plain", &json!({}), &error).await;
    assert!(w.labels().await.is_empty());
    assert!(w.audit().await.is_empty());
    w.drop().await;
}
