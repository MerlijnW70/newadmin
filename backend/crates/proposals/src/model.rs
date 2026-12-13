use kernel::UserId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::types::Uuid;
use tools::{Effect, registry};
use utoipa::ToSchema;

pub const PENDING: &str = "pending";
pub const REJECTED: &str = "rejected";
pub const APPLIED: &str = "applied";
pub const FAILED: &str = "failed";
pub const STATUSES: [&str; 4] = [PENDING, REJECTED, APPLIED, FAILED];
pub const PENDING_REVIEW: &str = "pending_review";
pub const HUMAN_APPROVED: &str = "human_approved";
pub const AUTO_APPROVED: &str = "auto_approved";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Chat,
    #[default]
    Api,
    Mcp,
    Extraction,
}

impl Origin {
    pub fn as_str(&self) -> &'static str {
        match self {
            Origin::Chat => "chat",
            Origin::Api => "api",
            Origin::Mcp => "mcp",
            Origin::Extraction => "extraction",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ProposalStepInput {
    pub tool: String,
    #[schema(value_type = Object)]
    pub input: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct ProposalStep {
    pub position: i32,
    pub tool: String,
    pub effect: Option<Effect>,
    #[schema(value_type = Object)]
    pub input: Value,
    #[schema(value_type = Option<Object>)]
    pub output: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct Proposal {
    pub id: Uuid,
    pub summary: String,
    pub status: String,
    pub version: i32,
    pub created_by: UserId,
    #[schema(format = DateTime)]
    pub created_at: String,
    pub decided_by: Option<UserId>,
    #[schema(format = DateTime)]
    pub decided_at: Option<String>,
    pub failed_step: Option<i32>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub approval: String,
    pub policy_version: Option<i32>,
    #[schema(format = DateTime)]
    pub due_at: String,
    pub overdue: bool,
    #[schema(format = DateTime)]
    pub acknowledged_at: Option<String>,
    pub acknowledged_by: Option<UserId>,
    pub origin: String,
    pub model: Option<String>,
    pub rationale: Option<String>,
    pub usage_id: Option<Uuid>,
    pub untrusted: bool,
    pub steps: Vec<ProposalStep>,
}

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct ProposalList {
    pub proposals: Vec<Proposal>,
}

pub fn effect_of(tool: &str) -> Option<Effect> {
    registry()
        .iter()
        .find(|spec| spec.name == tool)
        .map(|spec| spec.effect)
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct ProposalRow {
    pub(crate) id: Uuid,
    pub(crate) summary: String,
    pub(crate) status: String,
    pub(crate) version: i32,
    pub(crate) created_by: Uuid,
    pub(crate) created_at: String,
    pub(crate) decided_by: Option<Uuid>,
    pub(crate) decided_at: Option<String>,
    pub(crate) failed_step: Option<i32>,
    pub(crate) error_code: Option<String>,
    pub(crate) error_message: Option<String>,
    pub(crate) approval: String,
    pub(crate) policy_version: Option<i32>,
    pub(crate) due_at: String,
    pub(crate) overdue: bool,
    pub(crate) acknowledged_at: Option<String>,
    pub(crate) acknowledged_by: Option<Uuid>,
    pub(crate) origin: String,
    pub(crate) model: Option<String>,
    pub(crate) rationale: Option<String>,
    pub(crate) usage_id: Option<Uuid>,
    pub(crate) untrusted: bool,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct StepRow {
    pub(crate) proposal_id: Uuid,
    pub(crate) position: i32,
    pub(crate) tool: String,
    pub(crate) input: String,
    pub(crate) output: Option<String>,
}

pub(crate) const PROPOSAL_COLUMNS: &str = "id, summary, status, version, created_by, \
     to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS created_at, \
     decided_by, \
     to_char(decided_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS decided_at, \
     failed_step, error_code, error_message, approval, policy_version, \
     to_char(due_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS due_at, \
     (status = 'pending' AND due_at < now()) AS overdue, \
     to_char(acknowledged_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') \
     AS acknowledged_at, acknowledged_by, origin, model, rationale, usage_id, untrusted";

pub(crate) const STEP_COLUMNS: &str =
    "proposal_id, position, tool, input::text AS input, output::text AS output";

impl ProposalRow {
    pub(crate) fn with_steps(self, steps: Vec<ProposalStep>) -> Proposal {
        Proposal {
            id: self.id,
            summary: self.summary,
            status: self.status,
            version: self.version,
            created_by: UserId::from_uuid(self.created_by),
            created_at: self.created_at,
            decided_by: self.decided_by.map(UserId::from_uuid),
            decided_at: self.decided_at,
            failed_step: self.failed_step,
            error_code: self.error_code,
            error_message: self.error_message,
            approval: self.approval,
            policy_version: self.policy_version,
            due_at: self.due_at,
            overdue: self.overdue,
            acknowledged_at: self.acknowledged_at,
            acknowledged_by: self.acknowledged_by.map(UserId::from_uuid),
            origin: self.origin,
            model: self.model,
            rationale: self.rationale,
            usage_id: self.usage_id,
            untrusted: self.untrusted,
            steps,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_have_their_strings() {
        assert_eq!(Origin::Chat.as_str(), "chat");
        assert_eq!(Origin::Api.as_str(), "api");
        assert_eq!(Origin::Mcp.as_str(), "mcp");
        assert_eq!(Origin::Extraction.as_str(), "extraction");
        assert_eq!(Origin::default(), Origin::Api);
        for origin in [Origin::Chat, Origin::Api, Origin::Mcp, Origin::Extraction] {
            assert_eq!(serde_json::to_value(origin).unwrap(), origin.as_str());
        }
    }
}
