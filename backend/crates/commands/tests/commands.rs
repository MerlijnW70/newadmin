#![cfg(test)]

use std::collections::BTreeMap;

use commands::{Command, CommandCtx, list_recent};
use db::{Db, DbError, TestDb};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole, Permission, TenantId, UserId};
use org::{RenameOrganization, RenamedOrganization};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::types::Uuid;

#[derive(Serialize)]
struct WriteProbe {
    label: String,
}

impl Command for WriteProbe {
    const NAME: &'static str = "probe.write";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = (i32, Actor, TenantId, MembershipRole);

    async fn run(
        self,
        ctx: &mut CommandCtx<'_>,
    ) -> AppResult<(i32, Actor, TenantId, MembershipRole)> {
        let id = insert_probe(ctx, &self.label).await?;
        Ok((id, ctx.actor(), ctx.tenant(), ctx.role()))
    }
}

#[derive(Serialize)]
struct FailingProbe {
    label: String,
}

impl Command for FailingProbe {
    const NAME: &'static str = "probe.fail";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = ();

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<()> {
        insert_probe(ctx, &self.label).await?;
        Err(AppError::Conflict {
            code: "conflict",
            message: "Probe failed".into(),
        })
    }
}

#[derive(Serialize)]
struct SecretProbe {
    label: String,
    secret: String,
}

impl Command for SecretProbe {
    const NAME: &'static str = "probe.secret";
    const PERMISSION: Permission = Permission::ClientsRead;
    type Output = ();

    fn audit_input(&self) -> Value {
        json!({ "label": self.label })
    }

    async fn run(self, _ctx: &mut CommandCtx<'_>) -> AppResult<()> {
        Ok(())
    }
}

#[derive(Serialize)]
struct OutputProbe {
    label: String,
}

impl Command for OutputProbe {
    const NAME: &'static str = "probe.output";
    const PERMISSION: Permission = Permission::ClientsRead;
    type Output = i32;
    fn audit_output(output: &i32) -> Option<Value> {
        Some(json!({ "seen": output }))
    }
    async fn run(self, _ctx: &mut CommandCtx<'_>) -> AppResult<i32> {
        Ok(7)
    }
}

#[derive(Serialize)]
struct UnserializableProbe {
    pairs: BTreeMap<(u8, u8), u8>,
}

impl Command for UnserializableProbe {
    const NAME: &'static str = "probe.unserializable";
    const PERMISSION: Permission = Permission::ClientsRead;
    type Output = ();

    async fn run(self, _ctx: &mut CommandCtx<'_>) -> AppResult<()> {
        Ok(())
    }
}

#[derive(Serialize)]
struct ReachOrganization {
    other: TenantId,
}

impl Command for ReachOrganization {
    const NAME: &'static str = "probe.reach";
    const PERMISSION: Permission = Permission::OrgManage;
    type Output = (Option<String>, u64);

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<(Option<String>, u64)> {
        let name = sqlx::query_scalar("SELECT name FROM organizations WHERE id = $1")
            .bind(self.other.as_uuid())
            .fetch_optional(ctx.conn())
            .await
            .map_err(DbError::from)?;
        let updated = sqlx::query("UPDATE organizations SET name = 'Taken' WHERE id = $1")
            .bind(self.other.as_uuid())
            .execute(ctx.conn())
            .await
            .map_err(DbError::from)?;
        Ok((name, updated.rows_affected()))
    }
}

async fn insert_probe(ctx: &mut CommandCtx<'_>, label: &str) -> AppResult<i32> {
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

type S = String;
type AuditRow = (Uuid, Option<Uuid>, S, S, S, Option<S>, S);

struct World {
    test_db: TestDb,
    tenant: TenantId,
    other: TenantId,
    user: UserId,
}

impl World {
    fn db(&self) -> &Db {
        self.test_db.db()
    }

    fn actor(&self, kind: ActorKind) -> Actor {
        Actor {
            user_id: self.user,
            kind,
        }
    }

    async fn run<C: Command>(&self, role: MembershipRole, cmd: C) -> AppResult<C::Output> {
        let actor = self.actor(ActorKind::Human);
        commands::execute(self.db(), actor, self.tenant, role, cmd).await
    }

    async fn audit_rows(&self) -> Vec<AuditRow> {
        let sql = "SELECT organization_id, actor_user_id, actor_kind, command, outcome, \
                   error_code, input::text FROM audit_log ORDER BY id";
        let query = sqlx::query_as(sql);
        query.fetch_all(self.db().pool()).await.unwrap()
    }

    async fn probe_labels(&self) -> Vec<(Uuid, String)> {
        let sql = "SELECT organization_id, label FROM probes ORDER BY id";
        let query = sqlx::query_as(sql);
        query.fetch_all(self.db().pool()).await.unwrap()
    }

    async fn org_name(&self, org: TenantId) -> String {
        let sql = "SELECT name FROM organizations WHERE id = $1";
        let query = sqlx::query_scalar(sql).bind(org.as_uuid());
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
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

async fn world() -> World {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let tenant = insert_org(db, "alpha").await;
    let other = insert_org(db, "beta").await;
    let sql =
        "INSERT INTO users (email, display_name) VALUES ('ann@example.com', 'Ann') RETURNING id";
    let user = UserId::from_uuid(sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap());
    system(
        db,
        "CREATE TABLE probes (id serial PRIMARY KEY, organization_id uuid NOT NULL, label text NOT NULL); \
         GRANT SELECT, INSERT ON probes TO app_tenant; \
         GRANT USAGE ON SEQUENCE probes_id_seq TO app_tenant;",
    )
    .await;
    World {
        test_db,
        tenant,
        other,
        user,
    }
}

fn denied() -> AppError {
    AppError::Denied {
        code: "permission_denied",
    }
}

#[tokio::test]
async fn e1_denied_commands_leave_one_denied_audit_row_and_no_effect() {
    let w = world().await;
    let cmd = WriteProbe { label: "x".into() };
    assert_eq!(w.run(MembershipRole::ReadOnly, cmd).await, Err(denied()));
    let rows = w.audit_rows().await;
    let input = "{\"label\": \"x\"}".to_string();
    let expected = (
        w.tenant.as_uuid(),
        Some(w.user.as_uuid()),
        "human".into(),
        "probe.write".into(),
        "denied".into(),
        None,
        input,
    );
    assert_eq!(rows, vec![expected]);
    assert!(w.probe_labels().await.is_empty());
    w.drop().await;
}

#[tokio::test]
async fn e1_denied_is_returned_even_when_the_audit_write_fails() {
    let w = world().await;
    let actor = w.actor(ActorKind::Human);
    let missing = TenantId::new();
    let cmd = WriteProbe { label: "x".into() };
    let result = commands::execute(w.db(), actor, missing, MembershipRole::ReadOnly, cmd).await;
    assert_eq!(result, Err(denied()));
    assert!(w.audit_rows().await.is_empty());
    w.drop().await;
}

#[tokio::test]
async fn e2_ok_commands_keep_their_row_and_one_ok_audit_row() {
    let w = world().await;
    let cmd = WriteProbe {
        label: "kept".into(),
    };
    let (id, actor, tenant, role) = w.run(MembershipRole::Member, cmd).await.unwrap();
    assert!(id > 0);
    assert_eq!((actor, tenant), (w.actor(ActorKind::Human), w.tenant));
    assert_eq!(role, MembershipRole::Member);
    assert_eq!(
        w.probe_labels().await,
        vec![(w.tenant.as_uuid(), "kept".to_string())]
    );
    let rows = w.audit_rows().await;
    let input = "{\"label\": \"kept\"}".to_string();
    let expected = (
        w.tenant.as_uuid(),
        Some(w.user.as_uuid()),
        "human".into(),
        "probe.write".into(),
        "ok".into(),
        None,
        input,
    );
    assert_eq!(rows, vec![expected]);
    w.drop().await;
}

#[tokio::test]
async fn e2_failing_commands_roll_back_and_leave_one_error_audit_row() {
    let w = world().await;
    let cmd = FailingProbe {
        label: "lost".into(),
    };
    let result = w.run(MembershipRole::Owner, cmd).await;
    assert_eq!(
        result,
        Err(AppError::Conflict {
            code: "conflict",
            message: "Probe failed".into()
        })
    );
    assert!(w.probe_labels().await.is_empty());
    let rows = w.audit_rows().await;
    let input = "{\"label\": \"lost\"}".to_string();
    let code = Some("conflict".to_string());
    let expected = (
        w.tenant.as_uuid(),
        Some(w.user.as_uuid()),
        "human".into(),
        "probe.fail".into(),
        "error".into(),
        code,
        input,
    );
    assert_eq!(rows, vec![expected]);
    w.drop().await;
}

#[tokio::test]
async fn e2_errors_are_returned_even_when_the_audit_write_fails() {
    let w = world().await;
    let actor = w.actor(ActorKind::Human);
    let missing = TenantId::new();
    let cmd = FailingProbe {
        label: "lost".into(),
    };
    let result = commands::execute(w.db(), actor, missing, MembershipRole::Owner, cmd).await;
    assert_eq!(result.err().map(|e| e.code()), Some("conflict"));
    assert!(w.audit_rows().await.is_empty());
    assert!(w.probe_labels().await.is_empty());
    w.drop().await;
}

#[tokio::test]
async fn e3_overridden_audit_input_drops_the_secret() {
    let w = world().await;
    let cmd = SecretProbe {
        label: "l".into(),
        secret: "hunter2".into(),
    };
    assert!(!cmd.secret.is_empty());
    w.run(MembershipRole::ReadOnly, cmd).await.unwrap();
    let rows = w.audit_rows().await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].6, "{\"label\": \"l\"}");
    assert!(!rows[0].6.contains("secret"));
    assert!(!rows[0].6.contains("hunter2"));
    w.drop().await;
}

#[tokio::test]
async fn audit_output_wraps_the_input_and_none_keeps_the_plain_input() {
    let w = world().await;
    let cmd = OutputProbe { label: "o".into() };
    assert_eq!(w.run(MembershipRole::ReadOnly, cmd).await, Ok(7));
    let cmd = WriteProbe { label: "p".into() };
    w.run(MembershipRole::Member, cmd).await.unwrap();
    let rows: Vec<S> = w.audit_rows().await.into_iter().map(|row| row.6).collect();
    let wrapped = "{\"input\": {\"label\": \"o\"}, \"output\": {\"seen\": 7}}";
    assert_eq!(rows, [wrapped, "{\"label\": \"p\"}"]);
    w.drop().await;
}

#[tokio::test]
async fn default_audit_input_falls_back_to_an_empty_object() {
    let w = world().await;
    let cmd = UnserializableProbe {
        pairs: BTreeMap::from([((1, 2), 3)]),
    };
    assert_eq!(cmd.audit_input(), json!({}));
    w.run(MembershipRole::ReadOnly, cmd).await.unwrap();
    assert_eq!(w.audit_rows().await[0].6, "{}");
    w.drop().await;
}

#[tokio::test]
async fn e4_tenant_a_cannot_read_or_modify_tenant_b() {
    let w = world().await;
    let reach = ReachOrganization { other: w.other };
    assert_eq!(w.run(MembershipRole::Owner, reach).await, Ok((None, 0)));
    let own = ReachOrganization { other: w.tenant };
    assert_eq!(
        w.run(MembershipRole::Owner, own).await,
        Ok((Some("alpha".into()), 1))
    );
    assert_eq!(w.org_name(w.other).await, "beta");
    let rename = RenameOrganization {
        name: "  Alpha BV ".into(),
    };
    let renamed = w.run(MembershipRole::Owner, rename).await.unwrap();
    let expected = RenamedOrganization {
        id: w.tenant,
        name: "Alpha BV".into(),
        slug: "alpha".into(),
    };
    assert_eq!(renamed, expected);
    assert_eq!(w.org_name(w.tenant).await, "Alpha BV");
    assert_eq!(w.org_name(w.other).await, "beta");
    let actor = w.actor(ActorKind::Human);
    let missing = TenantId::new();
    let rename = RenameOrganization {
        name: "Ghost".into(),
    };
    let result = commands::execute(w.db(), actor, missing, MembershipRole::Owner, rename).await;
    assert_eq!(result, Err(AppError::NotFound));
    w.drop().await;
}

#[tokio::test]
async fn rename_validates_the_name_and_audits_the_error() {
    let w = world().await;
    let rename = RenameOrganization { name: "   ".into() };
    let error = w.run(MembershipRole::Admin, rename).await.unwrap_err();
    assert_eq!(error.code(), "validation_failed");
    assert_eq!(w.org_name(w.tenant).await, "alpha");
    let rows = w.audit_rows().await;
    assert_eq!(
        (rows[0].3.as_str(), rows[0].4.as_str()),
        ("org.rename", "error")
    );
    assert_eq!(rows[0].5.as_deref(), Some("validation_failed"));
    let member = RenameOrganization {
        name: "Nope".into(),
    };
    assert_eq!(w.run(MembershipRole::Member, member).await, Err(denied()));
    w.drop().await;
}

async fn tenant_statement_fails(w: &World, sql: &str) {
    let mut tx = w.db().tenant_tx(w.tenant).await.unwrap();
    let error = sqlx::query(sql).execute(tx.conn()).await.unwrap_err();
    let code = error
        .as_database_error()
        .and_then(|e| e.code())
        .map(|c| c.to_string());
    assert_eq!(code.as_deref(), Some("42501"), "{sql}: {error}");
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn e5_tenants_cannot_update_or_delete_audit_rows() {
    let w = world().await;
    w.run(MembershipRole::Owner, WriteProbe { label: "a".into() })
        .await
        .unwrap();
    tenant_statement_fails(&w, "UPDATE audit_log SET outcome = 'denied'").await;
    tenant_statement_fails(&w, "DELETE FROM audit_log").await;
    let rows = w.audit_rows().await;
    assert_eq!((rows.len(), rows[0].4.as_str()), (1, "ok"));
    w.drop().await;
}

#[tokio::test]
async fn e6_ai_actors_are_stored_as_ai_and_listed_newest_first() {
    let w = world().await;
    let ai = w.actor(ActorKind::Ai);
    for label in ["first", "second"] {
        let cmd = WriteProbe {
            label: label.into(),
        };
        commands::execute(w.db(), ai, w.tenant, MembershipRole::Owner, cmd)
            .await
            .unwrap();
    }
    let other = WriteProbe {
        label: "elsewhere".into(),
    };
    commands::execute(w.db(), ai, w.other, MembershipRole::Owner, other)
        .await
        .unwrap();
    let rows = w.audit_rows().await;
    assert!(rows.iter().all(|row| row.2 == "ai"));
    let entries = list_recent(w.db(), w.tenant, 10).await.unwrap();
    let labels: Vec<&Value> = entries.iter().map(|e| &e.input["label"]).collect();
    assert_eq!(labels, [&json!("second"), &json!("first")]);
    assert!(entries[0].id > entries[1].id);
    let first = &entries[0];
    assert_eq!(first.actor_user_id, Some(w.user));
    assert_eq!(
        (first.actor_kind.as_str(), first.command.as_str()),
        ("ai", "probe.write")
    );
    assert_eq!(
        (first.outcome.as_str(), first.error_code.clone()),
        ("ok", None)
    );
    assert_eq!(first.created_at.len(), 27, "{}", first.created_at);
    assert!(first.created_at.ends_with('Z') && first.created_at.contains('T'));
    let one = list_recent(w.db(), w.tenant, 1).await.unwrap();
    assert_eq!(one, entries[..1]);
    assert_eq!(list_recent(w.db(), w.tenant, 0).await.unwrap(), one);
    w.drop().await;
}
