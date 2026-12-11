use std::marker::PhantomData;

use commands::{Batch, Command, execute};
use db::Db;
use kernel::{Actor, AppError, AppResult, MembershipRole, Permission, TenantId};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use utoipa::ToSchema;

use crate::registry::{Effect, Tool, invoke, invoke_in};

pub const UNKNOWN_TOOL: &str = "unknown_tool";
pub const INVALID_TOOL_INPUT: &str = "invalid_tool_input";
pub const WRITE_TOOL_REQUIRED: &str = "write_tool_required";

#[derive(Debug, Clone, Copy)]
pub struct Call<'a> {
    pub db: &'a Db,
    pub actor: Actor,
    pub tenant: TenantId,
    pub role: MembershipRole,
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
        let result = execute(call.db, call.actor, call.tenant, call.role, command).await?;
        output(&result)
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
    let call = Call {
        db,
        actor,
        tenant,
        role,
    };
    invoke(call, name, input).await
}

pub async fn dispatch_in(batch: &mut Batch<'_>, name: &str, input: Value) -> AppResult<Value> {
    invoke_in(batch, name, input).await
}
