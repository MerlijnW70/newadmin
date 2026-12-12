#![cfg(test)]

use std::collections::BTreeMap;

use command_probes::{S, WriteProbe, denied, insert_probe, world};
use commands::{Command, CommandCtx};
use db::CONFLICT;
use kernel::{ActorKind, AppError, AppResult, MembershipRole, Permission, TenantId};
use serde::Serialize;
use serde_json::{Value, json};

#[path = "support/command_probes.rs"]
pub mod command_probes;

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
            code: CONFLICT,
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
            code: CONFLICT,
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
    assert_eq!(result.err().map(|e| e.code().as_str()), Some("conflict"));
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
