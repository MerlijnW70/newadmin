use std::marker::PhantomData;

use commands::{AuditTrail, Batch, Command, execute_with};
use db::Db;
use kernel::Code;
use kernel::{Actor, AppError, AppResult, MembershipRole, Permission, TenantId};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use utoipa::ToSchema;

use crate::registry::{Effect, Tool, invoke, invoke_in};

pub const UNKNOWN_TOOL: Code = Code::new("unknown_tool");
pub const INVALID_TOOL_INPUT: Code = Code::new("invalid_tool_input");
pub const WRITE_TOOL_REQUIRED: Code = Code::new("write_tool_required");

#[derive(Debug, Clone, Copy)]
pub struct Call<'a> {
    pub db: &'a Db,
    pub actor: Actor,
    pub tenant: TenantId,
    pub role: MembershipRole,
    pub trail: &'a AuditTrail,
}

pub fn unknown_tool(name: &str) -> AppError {
    AppError::BadRequest {
        code: UNKNOWN_TOOL,
        message: format!("Unknown tool: {name}"),
    }
}

pub fn write_tool_required(name: &str) -> AppError {
    AppError::BadRequest {
        code: WRITE_TOOL_REQUIRED,
        message: format!("Tool {name} does not write"),
    }
}

pub fn parse<T: DeserializeOwned>(input: Value) -> AppResult<T> {
    serde_json::from_value(input).map_err(|error| AppError::BadRequest {
        code: INVALID_TOOL_INPUT,
        message: error.to_string(),
    })
}

pub fn output<T: Serialize>(value: &T) -> AppResult<Value> {
    serde_json::to_value(value).map_err(|error| AppError::Internal(error.to_string()))
}

pub struct Write<C>(PhantomData<C>);

impl<C> Tool for Write<C>
where
    C: Command + DeserializeOwned + ToSchema,
    C::Output: Serialize,
{
    const NAME: &'static str = C::NAME;
    const PERMISSION: Permission = C::PERMISSION;
    const EFFECT: Effect = Effect::Write;
    type Input = C;

    async fn call(call: Call<'_>, input: Value) -> AppResult<Value> {
        let command = parse::<C>(input)?;
        let trail = call.trail.clone();
        let result = execute_with(call.db, call.actor, call.tenant, call.role, trail, command);
        output(&result.await?)
    }

    async fn call_in(batch: &mut Batch<'_>, input: Value) -> AppResult<Value> {
        let command = parse::<C>(input)?;
        output(&batch.run(command).await?)
    }
}

pub async fn dispatch(
    db: &Db,
    actor: Actor,
    tenant: TenantId,
    role: MembershipRole,
    name: &str,
    input: Value,
) -> AppResult<Value> {
    let trail = AuditTrail::default();
    dispatch_with(db, actor, tenant, role, name, input, &trail).await
}

pub async fn dispatch_with(
    db: &Db,
    actor: Actor,
    tenant: TenantId,
    role: MembershipRole,
    name: &str,
    input: Value,
    trail: &AuditTrail,
) -> AppResult<Value> {
    let call = Call {
        db,
        actor,
        tenant,
        role,
        trail,
    };
    invoke(call, name, input).await
}

pub async fn dispatch_in(batch: &mut Batch<'_>, name: &str, input: Value) -> AppResult<Value> {
    invoke_in(batch, name, input).await
}

#[cfg(test)]
mod tests {
    use commands::PERMISSION_DENIED;
    use db::TestDb;
    use kernel::{ActorKind, UserId};
    use serde_json::json;
    use sqlx::types::Uuid;

    use super::*;

    type Row = (String, String, String, Option<Uuid>);

    #[tokio::test]
    async fn writes_record_the_given_trail_when_they_succeed_or_are_denied() {
        let test_db = TestDb::create().await.unwrap();
        let db = test_db.db();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Fictional', 'fictional') \
                   RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap();
        let sql = "INSERT INTO users (email, display_name) \
                   VALUES ('agent.owner@example.com', 'Agent Owner') RETURNING id";
        let user: Uuid = sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap();
        let tenant = TenantId::from_uuid(org);
        let grant = Uuid::from_u128(7);
        let trail = AuditTrail {
            agent_grant: Some(grant),
            ..AuditTrail::default()
        };
        let agent = Actor {
            user_id: UserId::from_uuid(user),
            kind: ActorKind::Agent,
        };
        let input = json!({ "input": { "kind": "company", "name": "Fictional Mill BV" } });
        let name = "clients.create";
        let owner = MembershipRole::Owner;
        let created = dispatch_with(db, agent, tenant, owner, name, input.clone(), &trail).await;
        assert_eq!(created.unwrap()["name"], "Fictional Mill BV");
        let readonly = MembershipRole::ReadOnly;
        let denied = dispatch_with(db, agent, tenant, readonly, name, input.clone(), &trail).await;
        let refusal = AppError::Denied {
            code: PERMISSION_DENIED,
        };
        assert_eq!(denied, Err(refusal));
        dispatch(db, agent, tenant, owner, name, input)
            .await
            .unwrap();
        let sql = "SELECT command, outcome, actor_kind, agent_grant_id FROM audit_log ORDER BY id";
        let rows: Vec<Row> = sqlx::query_as(sql).fetch_all(db.pool()).await.unwrap();
        let row = |outcome: &str, grant: Option<Uuid>| -> Row {
            (name.into(), outcome.into(), "agent".into(), grant)
        };
        let expected = vec![
            row("ok", Some(grant)),
            row("denied", Some(grant)),
            row("ok", None),
        ];
        assert_eq!(rows, expected);
        test_db.drop_db().await.unwrap();
    }
}
