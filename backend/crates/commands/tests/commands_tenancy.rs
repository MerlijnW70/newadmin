#![cfg(test)]

use command_probes::{World, WriteProbe, denied, world};
use commands::{Command, CommandCtx, list_recent};
use db::DbError;
use kernel::{ActorKind, AppError, AppResult, MembershipRole, Permission, TenantId};
use org::{RenameOrganization, RenamedOrganization};
use serde::Serialize;
use serde_json::{Value, json};

#[path = "support/command_probes.rs"]
pub mod command_probes;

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
