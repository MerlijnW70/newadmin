use commands::{Command, CommandCtx};
use db::DbError;
use kernel::{AppError, AppResult, Permission, TenantId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::autonomy::load_policy;
use crate::model::{Proposal, ProposalStepInput};
use crate::query::load;
use crate::validate::{authorize, validate};

pub const OPEN: &str = "status IN ('pending', 'failed')";
pub const NOTHING_TO_ACKNOWLEDGE: &str = "nothing_to_acknowledge";
pub const UNACKNOWLEDGED: &str =
    "status = 'applied' AND approval = 'auto_approved' AND acknowledged_at IS NULL";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreateProposal {
    pub summary: String,
    pub steps: Vec<ProposalStepInput>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateProposal {
    pub id: Uuid,
    pub expected_version: i32,
    pub summary: String,
    pub steps: Vec<ProposalStepInput>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RejectProposal {
    pub id: Uuid,
    pub expected_version: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AcknowledgeProposal {
    pub id: Uuid,
    pub expected_version: i32,
}

pub fn stale_version() -> AppError {
    AppError::Conflict {
        code: "stale_version",
        message: "The proposal was changed by someone else".into(),
    }
}

pub fn proposal_not_open() -> AppError {
    AppError::Conflict {
        code: "proposal_not_open",
        message: "The proposal is no longer open".into(),
    }
}

pub fn nothing_to_acknowledge() -> AppError {
    AppError::Conflict {
        code: NOTHING_TO_ACKNOWLEDGE,
        message: "The proposal has no automatic change to acknowledge".into(),
    }
}

pub fn refusal(stored: Option<i32>, expected: i32) -> AppError {
    match stored {
        None => AppError::NotFound,
        Some(version) if version != expected => stale_version(),
        Some(_) => proposal_not_open(),
    }
}

async fn stored_version(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<i32>> {
    let stored = sqlx::query_scalar("SELECT version FROM ai_proposals WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(DbError::from)?;
    Ok(stored)
}

pub(crate) async fn refuse(conn: &mut PgConnection, id: Uuid, expected: i32) -> AppError {
    match stored_version(conn, id).await {
        Ok(stored) => refusal(stored, expected),
        Err(error) => error,
    }
}

pub fn acknowledge_refusal(stored: Option<i32>, expected: i32) -> AppError {
    match stored {
        Some(version) if version == expected => nothing_to_acknowledge(),
        other => refusal(other, expected),
    }
}

pub(crate) fn audit_summary(proposal: &Proposal) -> Value {
    json!({ "id": proposal.id, "status": proposal.status, "version": proposal.version })
}

async fn insert_steps(
    conn: &mut PgConnection,
    tenant: TenantId,
    id: Uuid,
    steps: &[ProposalStepInput],
) -> AppResult<()> {
    for (position, step) in steps.iter().enumerate() {
        let position = i32::try_from(position).map_err(|e| AppError::Internal(e.to_string()))?;
        sqlx::query(
            "INSERT INTO ai_proposal_steps (proposal_id, organization_id, position, tool, input) \
             VALUES ($1, $2, $3, $4, $5::jsonb)",
        )
        .bind(id)
        .bind(tenant.as_uuid())
        .bind(position)
        .bind(&step.tool)
        .bind(step.input.to_string())
        .execute(&mut *conn)
        .await
        .map_err(DbError::from)?;
    }
    Ok(())
}

async fn opened(
    ctx: &mut CommandCtx<'_>,
    id: Uuid,
    expected: i32,
    row: Option<Uuid>,
) -> AppResult<Uuid> {
    match row {
        Some(id) => Ok(id),
        None => Err(refuse(ctx.conn(), id, expected).await),
    }
}

impl Command for CreateProposal {
    const NAME: &'static str = "ai.create_proposal";
    const PERMISSION: Permission = Permission::AccountSelf;
    type Output = Proposal;

    fn audit_output(output: &Proposal) -> Option<Value> {
        Some(audit_summary(output))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Proposal> {
        let summary = validate(&self.summary, &self.steps)?;
        authorize(ctx.role(), &self.steps)?;
        let tenant = ctx.tenant();
        let policy = load_policy(ctx.conn()).await?;
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO ai_proposals (organization_id, created_by, summary, status, due_at) \
             VALUES ($1, $2, $3, 'pending', now() + make_interval(days => $4)) RETURNING id",
        )
        .bind(tenant.as_uuid())
        .bind(ctx.actor().user_id.as_uuid())
        .bind(summary)
        .bind(policy.deadline_days)
        .fetch_one(ctx.conn())
        .await
        .map_err(DbError::from)?;
        insert_steps(ctx.conn(), tenant, id, &self.steps).await?;
        load(ctx.conn(), id).await
    }
}

impl Command for UpdateProposal {
    const NAME: &'static str = "ai.update_proposal";
    const PERMISSION: Permission = Permission::AccountSelf;
    type Output = Proposal;

    fn audit_output(output: &Proposal) -> Option<Value> {
        Some(audit_summary(output))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Proposal> {
        let summary = validate(&self.summary, &self.steps)?;
        authorize(ctx.role(), &self.steps)?;
        let sql = format!(
            "UPDATE ai_proposals SET summary = $3, status = 'pending', failed_step = NULL, \
             error_code = NULL, error_message = NULL, version = version + 1, \
             updated_at = now() WHERE id = $1 AND version = $2 AND {OPEN} RETURNING id"
        );
        let row = sqlx::query_scalar(&sql)
            .bind(self.id)
            .bind(self.expected_version)
            .bind(summary)
            .fetch_optional(ctx.conn())
            .await
            .map_err(DbError::from)?;
        let id = opened(ctx, self.id, self.expected_version, row).await?;
        sqlx::query("DELETE FROM ai_proposal_steps WHERE proposal_id = $1")
            .bind(id)
            .execute(ctx.conn())
            .await
            .map_err(DbError::from)?;
        let tenant = ctx.tenant();
        insert_steps(ctx.conn(), tenant, id, &self.steps).await?;
        load(ctx.conn(), id).await
    }
}

impl Command for RejectProposal {
    const NAME: &'static str = "ai.reject_proposal";
    const PERMISSION: Permission = Permission::AccountSelf;
    type Output = Proposal;

    fn audit_output(output: &Proposal) -> Option<Value> {
        Some(audit_summary(output))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Proposal> {
        let sql = format!(
            "UPDATE ai_proposals SET status = 'rejected', decided_by = $3, decided_at = now(), \
             version = version + 1, updated_at = now() \
             WHERE id = $1 AND version = $2 AND {OPEN} RETURNING id"
        );
        let row = sqlx::query_scalar(&sql)
            .bind(self.id)
            .bind(self.expected_version)
            .bind(ctx.actor().user_id.as_uuid())
            .fetch_optional(ctx.conn())
            .await
            .map_err(DbError::from)?;
        let id = opened(ctx, self.id, self.expected_version, row).await?;
        load(ctx.conn(), id).await
    }
}

impl Command for AcknowledgeProposal {
    const NAME: &'static str = "ai.acknowledge_proposal";
    const PERMISSION: Permission = Permission::AccountSelf;
    type Output = Proposal;

    fn audit_output(output: &Proposal) -> Option<Value> {
        Some(audit_summary(output))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Proposal> {
        let sql = format!(
            "UPDATE ai_proposals SET acknowledged_at = now(), acknowledged_by = $3, \
             version = version + 1, updated_at = now() \
             WHERE id = $1 AND version = $2 AND {UNACKNOWLEDGED} RETURNING id"
        );
        let row = sqlx::query_scalar(&sql)
            .bind(self.id)
            .bind(self.expected_version)
            .bind(ctx.actor().user_id.as_uuid())
            .fetch_optional(ctx.conn())
            .await
            .map_err(DbError::from)?;
        match row {
            Some(id) => load(ctx.conn(), id).await,
            None => {
                let stored = stored_version(ctx.conn(), self.id).await?;
                Err(acknowledge_refusal(stored, self.expected_version))
            }
        }
    }
}
