use payments::validate::parse_cents;
use serde_json::Value;
use tools::{Effect, ToolSpec, registry};

use crate::model::ProposalStepInput;

pub const PROPOSE: &str = "propose";
pub const NOTIFY: &str = "notify";
pub const AUTONOMOUS: &str = "autonomous";
pub const DEFAULT_DEADLINE_DAYS: i32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Propose,
    Notify,
    Autonomous,
}

impl Level {
    pub fn parse(text: &str) -> Option<Level> {
        match text {
            PROPOSE => Some(Level::Propose),
            NOTIFY => Some(Level::Notify),
            AUTONOMOUS => Some(Level::Autonomous),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Level::Propose => PROPOSE,
            Level::Notify => NOTIFY,
            Level::Autonomous => AUTONOMOUS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolPolicy {
    pub tool: String,
    pub level: Level,
    pub max_cents: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutonomyPolicy {
    pub version: i32,
    pub deadline_days: i32,
    pub tools: Vec<ToolPolicy>,
}

impl Default for AutonomyPolicy {
    fn default() -> AutonomyPolicy {
        AutonomyPolicy {
            version: 0,
            deadline_days: DEFAULT_DEADLINE_DAYS,
            tools: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Review,
    AutoNotify,
    Autonomous,
}

pub fn spec_of(tool: &str) -> Option<&'static ToolSpec> {
    registry().iter().find(|spec| spec.name == tool)
}

pub fn amount_within(input: &Value, max_cents: i64) -> bool {
    match input.get("amount") {
        None => true,
        Some(Value::String(text)) => {
            parse_cents(text).is_some_and(|cents| cents.abs() <= max_cents)
        }
        Some(_) => false,
    }
}

fn level_of(policy: &AutonomyPolicy, step: &ProposalStepInput) -> Level {
    let automatable =
        spec_of(&step.tool).is_some_and(|spec| spec.effect == Effect::Write && spec.auto_allowed);
    let rule = policy.tools.iter().find(|rule| rule.tool == step.tool);
    match rule {
        Some(rule) if automatable => match rule.max_cents {
            Some(max) if !amount_within(&step.input, max) => Level::Propose,
            _ => rule.level,
        },
        _ => Level::Propose,
    }
}

pub fn evaluate(policy: &AutonomyPolicy, steps: &[ProposalStepInput]) -> Decision {
    let levels: Vec<Level> = steps.iter().map(|step| level_of(policy, step)).collect();
    if levels.is_empty() || levels.contains(&Level::Propose) {
        Decision::Review
    } else if levels.contains(&Level::Notify) {
        Decision::AutoNotify
    } else {
        Decision::Autonomous
    }
}
