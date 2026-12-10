use std::future::Future;

use db::TenantTx;
use kernel::{Actor, AppResult, MembershipRole, Permission, TenantId};
use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::PgConnection;

pub trait Command: Serialize + Send {
    const NAME: &'static str;
    const PERMISSION: Permission;
    type Output: Send;

    fn audit_input(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| Value::Object(Map::new()))
    }

    fn audit_output(_output: &Self::Output) -> Option<Value> {
        None
    }

    fn run(self, ctx: &mut CommandCtx<'_>) -> impl Future<Output = AppResult<Self::Output>> + Send;
}

pub struct CommandCtx<'a> {
    actor: Actor,
    role: MembershipRole,
    tx: TenantTx<'a>,
}

impl<'a> CommandCtx<'a> {
    pub(crate) fn new(actor: Actor, role: MembershipRole, tx: TenantTx<'a>) -> CommandCtx<'a> {
        CommandCtx { actor, role, tx }
    }

    pub(crate) fn into_tx(self) -> TenantTx<'a> {
        self.tx
    }

    pub fn actor(&self) -> Actor {
        self.actor
    }

    pub fn role(&self) -> MembershipRole {
        self.role
    }

    pub fn tenant(&self) -> TenantId {
        self.tx.tenant()
    }

    pub fn conn(&mut self) -> &mut PgConnection {
        self.tx.conn()
    }
}
