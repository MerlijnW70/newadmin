use db::Db;
use kernel::Code;
use kernel::{Actor, AppError, AppResult, MembershipRole, TenantId, role_allows};
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::audit::{AuditRecord, AuditTrail, Outcome, record_with};
use crate::command::{Command, CommandCtx};
use crate::event::queue;
use crate::idempotency::{current, mark_effect};

pub const PERMISSION_DENIED: Code = Code::new("permission_denied");

pub(crate) fn denied() -> AppError {
    AppError::Denied {
        code: PERMISSION_DENIED,
    }
}

pub(crate) fn audit<'a>(
    tenant: TenantId,
    actor: Actor,
    command: &'a str,
    outcome: Outcome,
    input: &'a Value,
) -> AuditRecord<'a> {
    AuditRecord {
        tenant,
        actor,
        command,
        outcome,
        error_code: None,
        input,
    }
}

async fn record_apart(db: &Db, entry: &AuditRecord<'_>, trail: &AuditTrail) -> AppResult<()> {
    let mut tx = db.tenant_tx(entry.tenant).await?;
    record_with(tx.conn(), entry, trail).await?;
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn record_failure(db: &Db, entry: AuditRecord<'_>, trail: &AuditTrail) {
    if let Err(failure) = record_apart(db, &entry, trail).await {
        tracing::error!(
            command = entry.command,
            outcome = entry.outcome.as_str(),
            error = %failure,
            "audit write failed"
        );
    }
}

pub(crate) fn failure<'a>(
    tenant: TenantId,
    actor: Actor,
    command: &'a str,
    input: &'a Value,
    error: &AppError,
) -> AuditRecord<'a> {
    AuditRecord {
        error_code: Some(error.code().as_str()),
        ..audit(tenant, actor, command, Outcome::Error, input)
    }
}

pub struct Batch<'a> {
    db: &'a Db,
    ctx: CommandCtx<'a>,
    trail: AuditTrail,
    last_audit: Option<i64>,
}

impl<'a> Batch<'a> {
    pub async fn begin(
        db: &'a Db,
        actor: Actor,
        tenant: TenantId,
        role: MembershipRole,
    ) -> AppResult<Batch<'a>> {
        let tx = db.tenant_tx(tenant).await?;
        Ok(Batch {
            db,
            ctx: CommandCtx::new(actor, role, tx),
            trail: AuditTrail::default(),
            last_audit: None,
        })
    }

    pub fn with_trail(self, proposal_id: Uuid, ai_model: Option<String>) -> Batch<'a> {
        Batch {
            trail: AuditTrail {
                subject: None,
                proposal_id: Some(proposal_id),
                ai_model,
                agent_grant: self.trail.agent_grant,
            },
            ..self
        }
    }

    pub fn with_origin(mut self, origin: String) -> Batch<'a> {
        self.ctx.set_origin(origin);
        self
    }

    pub fn with_audit_trail(self, trail: AuditTrail) -> Batch<'a> {
        Batch { trail, ..self }
    }

    pub fn with_agent(self, grant_id: Uuid) -> Batch<'a> {
        Batch {
            trail: AuditTrail {
                agent_grant: Some(grant_id),
                ..self.trail
            },
            ..self
        }
    }

    pub(crate) async fn attempt<C: Command>(&mut self, cmd: C) -> AppResult<AppResult<C::Output>> {
        if !role_allows(self.ctx.role(), C::PERMISSION) {
            return Ok(Err(denied()));
        }
        let input = cmd.audit_input();
        let output = match cmd.run(&mut self.ctx).await {
            Ok(output) => output,
            Err(error) => return Ok(Err(error)),
        };
        let recorded = match C::audit_output(&output) {
            Some(out) => json!({ "input": input, "output": out }),
            None => input,
        };
        let (tenant, actor) = (self.ctx.tenant(), self.ctx.actor());
        let entry = audit(tenant, actor, C::NAME, Outcome::Ok, &recorded);
        let trail = AuditTrail {
            subject: C::audit_subject(&output),
            ..self.trail.clone()
        };
        let audit_id = record_with(self.ctx.conn(), &entry, &trail).await?;
        queue(self.ctx.conn(), tenant, audit_id, &C::events(&output)).await?;
        self.last_audit = Some(audit_id);
        Ok(Ok(output))
    }

    pub async fn run<C: Command>(&mut self, cmd: C) -> AppResult<C::Output> {
        self.attempt(cmd).await?
    }

    pub fn conn(&mut self) -> &mut PgConnection {
        self.ctx.conn()
    }

    pub async fn commit(mut self) -> AppResult<()> {
        if let Some(claim) = current() {
            mark_effect(self.ctx.conn(), claim, self.last_audit).await?;
        }
        self.ctx.into_tx().commit().await?;
        Ok(())
    }

    pub(crate) async fn abort(self, entry: AuditRecord<'_>) {
        if let Err(failure) = self.ctx.into_tx().rollback().await {
            tracing::error!(command = entry.command, error = %failure, "rollback failed");
        }
        record_failure(self.db, entry, &self.trail).await;
    }

    pub async fn fail(self, command: &str, input: &Value, error: &AppError) {
        let (tenant, actor) = (self.ctx.tenant(), self.ctx.actor());
        let entry = if *error == denied() {
            audit(tenant, actor, command, Outcome::Denied, input)
        } else {
            failure(tenant, actor, command, input, error)
        };
        self.abort(entry).await;
    }
}
