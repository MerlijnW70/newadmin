use db::Db;
use kernel::{AppResult, MembershipRole, TenantId, UserId};
use sqlx::types::Uuid;

use crate::apply::{Approval, apply_as};
use crate::autonomy::load_policy;
use crate::model::{Proposal, ProposalStepInput};
use crate::policy::{AutonomyPolicy, Decision, evaluate};
use crate::query::load;

pub fn approval_for(policy: &AutonomyPolicy, proposal: &Proposal) -> Option<Approval> {
    let steps: Vec<ProposalStepInput> = proposal
        .steps
        .iter()
        .map(|step| ProposalStepInput {
            tool: step.tool.clone(),
            input: step.input.clone(),
        })
        .collect();
    let acknowledge = match evaluate(policy, &steps) {
        Decision::Review => return None,
        Decision::AutoNotify => false,
        Decision::Autonomous => true,
    };
    Some(Approval::Auto {
        policy_version: policy.version,
        acknowledge,
    })
}

pub async fn settle(
    db: &Db,
    user: UserId,
    tenant: TenantId,
    role: MembershipRole,
    proposal_id: Uuid,
) -> AppResult<Proposal> {
    let mut tx = db.tenant_tx(tenant).await?;
    let proposal = load(tx.conn(), proposal_id).await?;
    let policy = load_policy(tx.conn()).await?;
    tx.commit().await?;
    match approval_for(&policy, &proposal) {
        None => Ok(proposal),
        Some(approval) => {
            let target = (proposal.id, proposal.version);
            apply_as(db, (user, approval), tenant, role, target).await
        }
    }
}
