use db::Db;
use kernel::{Actor, AppError, AppResult, MembershipRole, TenantId, role_allows};
use serde_json::{Value, json};

use crate::audit::{AuditRecord, Outcome, record};
use crate::command::{Command, CommandCtx};

pub const PERMISSION_DENIED: &str = "permission_denied";

async fn record_apart(db: &Db, entry: &AuditRecord<'_>) -> AppResult<()> {
    let mut tx = db.tenant_tx(entry.tenant).await?;
    record(tx.conn(), entry).await?;
    tx.commit().await?;
    Ok(())
}

async fn record_failure(db: &Db, entry: AuditRecord<'_>) {
    if let Err(failure) = record_apart(db, &entry).await {
        tracing::error!(
            command = entry.command,
            outcome = entry.outcome.as_str(),
            error = %failure,
            "audit write failed"
        );
    }
}

fn audit<'a>(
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

pub async fn execute<C: Command>(
    db: &Db,
    actor: Actor,
    tenant: TenantId,
    role: MembershipRole,
    cmd: C,
) -> AppResult<C::Output> {
    let input = cmd.audit_input();
    if !role_allows(role, C::PERMISSION) {
        let entry = audit(tenant, actor, C::NAME, Outcome::Denied, &input);
        record_failure(db, entry).await;
        return Err(AppError::Denied {
            code: PERMISSION_DENIED,
        });
    }
    let mut ctx = CommandCtx::new(actor, role, db.tenant_tx(tenant).await?);
    match cmd.run(&mut ctx).await {
        Ok(output) => {
            let recorded = match C::audit_output(&output) {
                Some(out) => json!({ "input": input, "output": out }),
                None => input,
            };
            let mut tx = ctx.into_tx();
            let entry = audit(tenant, actor, C::NAME, Outcome::Ok, &recorded);
            record(tx.conn(), &entry).await?;
            tx.commit().await?;
            Ok(output)
        }
        Err(error) => {
            if let Err(failure) = ctx.into_tx().rollback().await {
                tracing::error!(command = C::NAME, error = %failure, "rollback failed");
            }
            let entry = AuditRecord {
                error_code: Some(error.code()),
                ..audit(tenant, actor, C::NAME, Outcome::Error, &input)
            };
            record_failure(db, entry).await;
            Err(error)
        }
    }
}
