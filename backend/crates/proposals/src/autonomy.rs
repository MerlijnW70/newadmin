use std::collections::BTreeSet;

use commands::{Command, CommandCtx};
use db::{Db, DbError};
use kernel::Code;
use kernel::money::{Currency, Money};
use kernel::{AppError, AppResult, FieldError, Permission, TenantId};
use payments::validate::parse_cents;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use tools::{Effect, UNKNOWN_TOOL, WRITE_TOOL_REQUIRED, registry};
use utoipa::ToSchema;

use crate::commands::stale_version;
use crate::policy::{AutonomyPolicy, Level, ToolPolicy, spec_of};

pub const UPDATE_AUTONOMY: &str = "ai.update_autonomy";
pub const MIN_DEADLINE_DAYS: i32 = 1;
pub const MAX_DEADLINE_DAYS: i32 = 10;
pub use kernel::codes::INVALID_RANGE;
pub const INVALID_LEVEL: Code = Code::new("invalid_level");
pub const APPROVAL_REQUIRED: Code = Code::new("approval_required");
pub use kernel::codes::INVALID_AMOUNT;
pub const DUPLICATE_TOOL: Code = Code::new("duplicate_tool");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ToolAutonomy {
    pub tool: String,
    pub level: String,
    pub max_amount: Option<String>,
    pub max_amount_per_day: Option<String>,
    pub auto_allowed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct AutonomyView {
    pub version: i32,
    pub deadline_days: i32,
    pub tools: Vec<ToolAutonomy>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ToolAutonomyInput {
    pub tool: String,
    pub level: String,
    pub max_amount: Option<String>,
    pub max_amount_per_day: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateAutonomy {
    pub expected_version: i32,
    pub deadline_days: i32,
    pub tools: Vec<ToolAutonomyInput>,
}

pub async fn load_policy(conn: &mut PgConnection) -> AppResult<AutonomyPolicy> {
    let stored: Option<(i32, i32)> =
        sqlx::query_as("SELECT version, deadline_days FROM ai_autonomy")
            .fetch_optional(&mut *conn)
            .await
            .map_err(DbError::from)?;
    let rows: Vec<(String, String, Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT tool, level, (max_amount * 100)::bigint, (max_amount_per_day * 100)::bigint \
         FROM ai_tool_autonomy ORDER BY tool",
    )
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    let mut policy = AutonomyPolicy::default();
    if let Some((version, deadline_days)) = stored {
        policy.version = version;
        policy.deadline_days = deadline_days;
    }
    policy.tools = rows
        .into_iter()
        .map(|(tool, level, max_cents, max_cents_per_day)| ToolPolicy {
            tool,
            level: Level::parse(&level).unwrap_or(Level::Propose),
            max_cents,
            max_cents_per_day,
        })
        .collect();
    Ok(policy)
}

fn plain(cents: i64) -> String {
    Money::from_cents(cents, Currency::Eur).to_plain_string()
}

pub fn view_of(policy: &AutonomyPolicy) -> AutonomyView {
    let tools = registry()
        .iter()
        .filter(|spec| spec.effect == Effect::Write)
        .map(|spec| {
            let rule = policy.tools.iter().find(|rule| rule.tool == spec.name);
            let max = rule.and_then(|rule| rule.max_cents);
            let per_day = rule.and_then(|rule| rule.max_cents_per_day);
            ToolAutonomy {
                tool: spec.name.to_string(),
                level: rule
                    .map_or(Level::Propose, |rule| rule.level)
                    .as_str()
                    .into(),
                max_amount: max.map(plain),
                max_amount_per_day: per_day.map(plain),
                auto_allowed: spec.auto_allowed,
            }
        })
        .collect();
    AutonomyView {
        version: policy.version,
        deadline_days: policy.deadline_days,
        tools,
    }
}

pub async fn autonomy_view(db: &Db, tenant: TenantId) -> AppResult<AutonomyView> {
    let mut tx = db.tenant_tx(tenant).await?;
    let policy = load_policy(tx.conn()).await?;
    tx.commit().await?;
    Ok(view_of(&policy))
}

fn field(field: String, code: Code, message: &str) -> FieldError {
    FieldError {
        field,
        code,
        detail: None,
        message: message.into(),
    }
}

fn tool_errors(index: usize, input: &ToolAutonomyInput) -> Vec<FieldError> {
    let mut errors = Vec::new();
    let tool = format!("tools[{index}].tool");
    let level = format!("tools[{index}].level");
    let spec = spec_of(&input.tool);
    match spec {
        None => errors.push(field(tool, UNKNOWN_TOOL, "Unknown tool")),
        Some(spec) if spec.effect != Effect::Write => {
            errors.push(field(
                tool,
                WRITE_TOOL_REQUIRED,
                "Tool must be a write tool",
            ));
        }
        Some(_) => {}
    }
    match Level::parse(&input.level) {
        None => {
            let message = "Level must be propose, notify or autonomous";
            errors.push(field(level, INVALID_LEVEL, message));
        }
        Some(Level::Propose) => {}
        Some(_) if spec.is_some_and(|spec| spec.effect == Effect::Write && !spec.auto_allowed) => {
            let message = "This tool always needs a human approval";
            errors.push(field(level, APPROVAL_REQUIRED, message));
        }
        Some(_) => {}
    }
    let amounts = [
        ("max_amount", &input.max_amount),
        ("max_amount_per_day", &input.max_amount_per_day),
    ];
    for (name, amount) in amounts {
        let amount = amount.as_deref();
        if amount.is_some_and(|text| parse_cents(text).is_none_or(|cents| cents <= 0)) {
            let message = "Maximum amount must be a positive number with at most 2 decimals";
            errors.push(field(
                format!("tools[{index}].{name}"),
                INVALID_AMOUNT,
                message,
            ));
        }
    }
    errors
}

pub fn validate_autonomy(input: &UpdateAutonomy) -> AppResult<()> {
    let mut errors = Vec::new();
    if !(MIN_DEADLINE_DAYS..=MAX_DEADLINE_DAYS).contains(&input.deadline_days) {
        let message = "Deadline must be 1 to 10 days";
        errors.push(field("deadline_days".into(), INVALID_RANGE, message));
    }
    for (index, tool) in input.tools.iter().enumerate() {
        errors.extend(tool_errors(index, tool));
    }
    let names: BTreeSet<&str> = input.tools.iter().map(|tool| tool.tool.as_str()).collect();
    if names.len() != input.tools.len() {
        let message = "A tool is listed more than once";
        errors.push(field("tools".into(), DUPLICATE_TOOL, message));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(AppError::Validation { fields: errors })
    }
}

impl UpdateAutonomy {
    async fn bump(&self, ctx: &mut CommandCtx<'_>) -> AppResult<Option<i32>> {
        let tenant = ctx.tenant().as_uuid();
        let user = ctx.actor().user_id.as_uuid();
        let query = if self.expected_version == 0 {
            sqlx::query_scalar(
                "INSERT INTO ai_autonomy (organization_id, deadline_days, updated_by) \
                 VALUES ($1, $2, $3) ON CONFLICT (organization_id) DO NOTHING RETURNING version",
            )
        } else {
            sqlx::query_scalar(
                "UPDATE ai_autonomy SET deadline_days = $3, updated_by = $4, \
                 version = version + 1, updated_at = now() \
                 WHERE version = $1 AND organization_id = $2 RETURNING version",
            )
            .bind(self.expected_version)
        };
        let version = query
            .bind(tenant)
            .bind(self.deadline_days)
            .bind(user)
            .fetch_optional(ctx.conn())
            .await
            .map_err(DbError::from)?;
        Ok(version)
    }
}

impl Command for UpdateAutonomy {
    const NAME: &'static str = UPDATE_AUTONOMY;
    const PERMISSION: Permission = Permission::OrgManage;
    type Output = AutonomyView;

    fn audit_output(output: &AutonomyView) -> Option<Value> {
        Some(json!({ "version": output.version }))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<AutonomyView> {
        validate_autonomy(&self)?;
        self.bump(ctx).await?.ok_or_else(stale_version)?;
        let tenant = ctx.tenant().as_uuid();
        for tool in &self.tools {
            sqlx::query(
                "INSERT INTO ai_tool_autonomy \
                 (organization_id, tool, level, max_amount, max_amount_per_day) \
                 VALUES ($1, $2, $3, $4::numeric, $5::numeric) \
                 ON CONFLICT (organization_id, tool) DO UPDATE SET level = EXCLUDED.level, \
                 max_amount = EXCLUDED.max_amount, \
                 max_amount_per_day = EXCLUDED.max_amount_per_day",
            )
            .bind(tenant)
            .bind(&tool.tool)
            .bind(&tool.level)
            .bind(tool.max_amount.as_deref())
            .bind(tool.max_amount_per_day.as_deref())
            .execute(ctx.conn())
            .await
            .map_err(DbError::from)?;
        }
        let names: Vec<&str> = self.tools.iter().map(|tool| tool.tool.as_str()).collect();
        sqlx::query(
            "UPDATE ai_tool_autonomy SET level = 'propose', max_amount = NULL, \
             max_amount_per_day = NULL \
             WHERE organization_id = $1 AND NOT (tool = ANY($2))",
        )
        .bind(tenant)
        .bind(&names)
        .execute(ctx.conn())
        .await
        .map_err(DbError::from)?;
        let policy = load_policy(ctx.conn()).await?;
        Ok(view_of(&policy))
    }
}
