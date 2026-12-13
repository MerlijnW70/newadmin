use std::collections::BTreeMap;

use db::{Db, DbError};
use kernel::{AppError, AppResult, MembershipRole, TenantId, UserId};
use serde_json::Value;
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::apply::{Approval, apply_as};
use crate::autonomy::load_policy;
use crate::model::{Proposal, ProposalStepInput};
use crate::policy::{AutonomyPolicy, CLIENT_EDITS, Decision, Facts, evaluate_with};
use crate::query::load;

pub fn approval_for(
    policy: &AutonomyPolicy,
    proposal: &Proposal,
    facts: &Facts,
) -> Option<Approval> {
    let steps: Vec<ProposalStepInput> = proposal
        .steps
        .iter()
        .map(|step| ProposalStepInput {
            tool: step.tool.clone(),
            input: step.input.clone(),
        })
        .collect();
    let acknowledge = match evaluate_with(policy, &steps, facts) {
        Decision::Review => return None,
        Decision::AutoNotify => false,
        Decision::Autonomous => true,
    };
    Some(Approval::Auto {
        policy_version: policy.version,
        acknowledge,
    })
}

async fn current_of(conn: &mut PgConnection, tool: &str, input: &Value) -> AppResult<Value> {
    let id = input["id"].as_str().and_then(|id| Uuid::parse_str(id).ok());
    let Some(id) = id.filter(|_| CLIENT_EDITS.contains(&tool)) else {
        return Ok(Value::Null);
    };
    let found: Option<String> = sqlx::query_scalar(
        "SELECT jsonb_build_object('input', to_jsonb(c))::text FROM clients c WHERE c.id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    match found {
        Some(text) => serde_json::from_str(&text).map_err(|e| AppError::Internal(e.to_string())),
        None => Ok(Value::Null),
    }
}

async fn spent_cents(conn: &mut PgConnection, tools: &[&str]) -> AppResult<BTreeMap<String, i64>> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT s.tool, (COALESCE(sum(abs(COALESCE( \
         CASE WHEN jsonb_typeof(s.input -> 'amount') = 'string' \
         THEN (s.input ->> 'amount')::numeric END, \
         (s.output ->> 'amount')::numeric))), 0) * 100)::bigint \
         FROM ai_proposal_steps s JOIN ai_proposals p ON p.id = s.proposal_id \
         WHERE p.status = 'applied' AND p.approval = 'auto_approved' \
         AND p.decided_at > now() - interval '24 hours' AND s.tool = ANY($1) \
         GROUP BY s.tool",
    )
    .bind(tools)
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    Ok(rows.into_iter().collect())
}

pub async fn facts_for(conn: &mut PgConnection, proposal: &Proposal) -> AppResult<Facts> {
    let mut current = Vec::new();
    for step in &proposal.steps {
        current.push(current_of(&mut *conn, &step.tool, &step.input).await?);
    }
    let tools: Vec<&str> = proposal
        .steps
        .iter()
        .map(|step| step.tool.as_str())
        .collect();
    Ok(Facts {
        untrusted: proposal.untrusted,
        spent_cents: spent_cents(conn, &tools).await?,
        current,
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
    let facts = facts_for(tx.conn(), &proposal).await?;
    tx.commit().await?;
    match approval_for(&policy, &proposal, &facts) {
        None => Ok(proposal),
        Some(approval) => {
            let target = (proposal.id, proposal.version);
            apply_as(db, (user, approval), tenant, role, target).await
        }
    }
}
