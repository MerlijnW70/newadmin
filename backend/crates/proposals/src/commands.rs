use commands::{Command, CommandCtx, DomainEvent, SubjectType, after_state, topics};
use db::DbError;
use kernel::Code;
use kernel::codes::STALE_VERSION;
use kernel::{ActorKind, AppError, AppResult, FieldError, Permission, TenantId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::autonomy::load_policy;
use crate::codes::PROPOSAL_NOT_OPEN;
use crate::edit_rights::ensure_may_change;
use crate::model::{Origin, Proposal, ProposalStep, ProposalStepInput};
use crate::query::load;
use crate::validate::INVALID_LENGTH;
use crate::validate::{authorize, validate};

pub const OPEN: &str = "status IN ('pending', 'failed')";
pub const NOTHING_TO_ACKNOWLEDGE: Code = Code::new("nothing_to_acknowledge");
pub const UNACKNOWLEDGED: &str =
    "status = 'applied' AND approval = 'auto_approved' AND acknowledged_at IS NULL";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CreateProposal {
    pub summary: String,
    pub steps: Vec<ProposalStepInput>,
    pub rationale: Option<String>,
    pub origin: Origin,
    pub model: Option<String>,
    pub usage_id: Option<Uuid>,
    pub untrusted: bool,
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

pub const MAX_RATIONALE_CHARS: usize = 4000;

pub fn invalid_rationale() -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: "rationale".into(),
            code: INVALID_LENGTH,
            detail: None,
            message: format!("Rationale must be at most {MAX_RATIONALE_CHARS} characters"),
        }],
    }
}

pub fn normalize_rationale(rationale: Option<&str>) -> AppResult<Option<String>> {
    let trimmed = rationale.map(str::trim).unwrap_or_default();
    match trimmed.chars().count() {
        0 => Ok(None),
        count if count <= MAX_RATIONALE_CHARS => Ok(Some(trimmed.to_string())),
        _ => Err(invalid_rationale()),
    }
}

pub fn stale_version() -> AppError {
    AppError::Conflict {
        code: STALE_VERSION,
        message: "The proposal was changed by someone else".into(),
    }
}

pub fn proposal_not_open() -> AppError {
    AppError::Conflict {
        code: PROPOSAL_NOT_OPEN,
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

pub fn edit_count(kind: ActorKind) -> i32 {
    i32::from(kind == ActorKind::Human)
}

pub fn distinct_tools(steps: &[ProposalStep]) -> Vec<&str> {
    let mut ordered: Vec<&ProposalStep> = steps.iter().collect();
    ordered.sort_by_key(|step| step.position);
    let mut tools: Vec<&str> = Vec::new();
    for step in ordered {
        if !tools.contains(&step.tool.as_str()) {
            tools.push(&step.tool);
        }
    }
    tools
}

impl Command for CreateProposal {
    const NAME: &'static str = "ai.create_proposal";
    const PERMISSION: Permission = Permission::AccountSelf;
    type Output = Proposal;

    fn audit_output(output: &Proposal) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Proposal) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Proposal, output.id))
    }

    fn events(output: &Proposal) -> Vec<DomainEvent> {
        vec![DomainEvent {
            topic: topics::PROPOSAL_CREATED,
            subject: Some((SubjectType::Proposal, output.id)),
            payload: json!({
                "proposal_id": output.id,
                "tools": distinct_tools(&output.steps),
            }),
        }]
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Proposal> {
        let summary = validate(&self.summary, &self.steps)?;
        let rationale = normalize_rationale(self.rationale.as_deref())?;
        authorize(ctx.role(), &self.steps)?;
        let tenant = ctx.tenant();
        let policy = load_policy(ctx.conn()).await?;
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO ai_proposals (organization_id, created_by, summary, status, due_at, \
             origin, model, rationale, usage_id, untrusted) \
             VALUES ($1, $2, $3, 'pending', now() + make_interval(days => $4), $5, $6, $7, $8, \
             $9) \
             RETURNING id",
        )
        .bind(tenant.as_uuid())
        .bind(ctx.actor().user_id.as_uuid())
        .bind(summary)
        .bind(policy.deadline_days)
        .bind(self.origin.as_str())
        .bind(self.model)
        .bind(rationale)
        .bind(self.usage_id)
        .bind(self.untrusted)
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
        after_state(output)
    }

    fn audit_subject(output: &Proposal) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Proposal, output.id))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Proposal> {
        ensure_may_change(ctx, self.id).await?;
        let summary = validate(&self.summary, &self.steps)?;
        authorize(ctx.role(), &self.steps)?;
        let sql = format!(
            "UPDATE ai_proposals SET summary = $3, status = 'pending', failed_step = NULL, \
             error_code = NULL, error_message = NULL, version = version + 1, \
             human_edits = human_edits + $4, updated_at = now() \
             WHERE id = $1 AND version = $2 AND {OPEN} RETURNING id"
        );
        let row = sqlx::query_scalar(&sql)
            .bind(self.id)
            .bind(self.expected_version)
            .bind(summary)
            .bind(edit_count(ctx.actor().kind))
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
        after_state(output)
    }

    fn audit_subject(output: &Proposal) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Proposal, output.id))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Proposal> {
        ensure_may_change(ctx, self.id).await?;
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
        after_state(output)
    }

    fn audit_subject(output: &Proposal) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Proposal, output.id))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Proposal> {
        ensure_may_change(ctx, self.id).await?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rationales_are_trimmed_optional_and_limited() {
        assert_eq!(normalize_rationale(None), Ok(None));
        assert_eq!(normalize_rationale(Some("")), Ok(None));
        assert_eq!(normalize_rationale(Some("  \n ")), Ok(None));
        assert_eq!(normalize_rationale(Some(" Why ")), Ok(Some("Why".into())));
        let longest = "é".repeat(4000);
        assert_eq!(
            normalize_rationale(Some(&format!(" {longest} "))),
            Ok(Some(longest.clone()))
        );
        let too_long = "a".repeat(4001);
        assert_eq!(
            normalize_rationale(Some(&too_long)),
            Err(invalid_rationale())
        );
        let AppError::Validation { fields } = invalid_rationale() else {
            unreachable!()
        };
        let found: Vec<_> = fields
            .iter()
            .map(|f| (f.field.as_str(), f.code.as_str()))
            .collect();
        assert_eq!(found, [("rationale", "invalid_length")]);
        assert_eq!(MAX_RATIONALE_CHARS, 4000);
    }

    #[test]
    fn tools_are_distinct_in_step_order() {
        let step = |position, tool: &str| ProposalStep {
            position,
            tool: tool.into(),
            effect: None,
            input: Value::Null,
            output: None,
        };
        let steps = [
            step(3, "documents.add_line"),
            step(1, "clients.create"),
            step(4, "clients.create"),
            step(2, "documents.create"),
            step(5, "documents.add_line"),
        ];
        let expected = ["clients.create", "documents.create", "documents.add_line"];
        assert_eq!(distinct_tools(&steps), expected);
        assert!(distinct_tools(&[]).is_empty());
    }
}
