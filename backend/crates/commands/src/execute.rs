use db::Db;
use kernel::{Actor, AppResult, MembershipRole, TenantId, role_allows};

use crate::audit::{AuditTrail, Outcome};
use crate::batch::{Batch, audit, denied, failure, record_failure};
use crate::command::Command;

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
        record_failure(db, entry, &AuditTrail::default()).await;
        return Err(denied());
    }
    let mut batch = Batch::begin(db, actor, tenant, role).await?;
    match batch.attempt(cmd).await? {
        Ok(output) => {
            batch.commit().await?;
            Ok(output)
        }
        Err(error) => {
            batch
                .abort(failure(tenant, actor, C::NAME, &input, &error))
                .await;
            Err(error)
        }
    }
}
