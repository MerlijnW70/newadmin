use std::collections::BTreeMap;

use payments::validate::parse_cents;
use serde_json::Value;
use tools::{Effect, ToolSpec, registry};

use crate::model::ProposalStepInput;

pub const PROPOSE: &str = "propose";
pub const NOTIFY: &str = "notify";
pub const AUTONOMOUS: &str = "autonomous";
pub const DEFAULT_DEADLINE_DAYS: i32 = 3;
pub const CLIENT_EDITS: [&str; 1] = ["clients.update"];
pub const RECIPIENT_FIELDS: [(&str, &[&str]); 2] = [
    (
        "clients.update",
        &["/input/email", "/input/vat_number", "/input/coc_number"],
    ),
    ("mail.send_document", &["/to", "/cc"]),
];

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
    pub max_cents_per_day: Option<i64>,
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

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub untrusted: bool,
    pub spent_cents: BTreeMap<String, i64>,
    pub current: Vec<Value>,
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

pub fn cents_of(input: &Value) -> Option<i64> {
    match input.get("amount") {
        None => Some(0),
        Some(Value::String(text)) => parse_cents(text).map(i64::abs),
        Some(_) => None,
    }
}

pub fn amount_within(input: &Value, max_cents: i64) -> bool {
    cents_of(input).is_some_and(|cents| cents <= max_cents)
}

pub fn total_cents(steps: &[ProposalStepInput], tool: &str) -> Option<i64> {
    steps
        .iter()
        .filter(|step| step.tool == tool)
        .try_fold(0_i64, |sum, step| sum.checked_add(cents_of(&step.input)?))
}

pub fn recipient_fields(tool: &str) -> &'static [&'static str] {
    RECIPIENT_FIELDS
        .iter()
        .find(|(name, _)| *name == tool)
        .map_or(&[], |(_, fields)| fields)
}

fn filled(value: Option<&Value>) -> Option<&Value> {
    value.filter(|value| match value {
        Value::Null => false,
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        _ => true,
    })
}

pub fn changes_recipient(step: &ProposalStepInput, current: &Value) -> bool {
    recipient_fields(&step.tool)
        .iter()
        .any(|field| filled(step.input.pointer(field)) != filled(current.pointer(field)))
}

fn level_of(
    policy: &AutonomyPolicy,
    steps: &[ProposalStepInput],
    facts: &Facts,
    at: usize,
    step: &ProposalStepInput,
) -> Level {
    let current = facts.current.get(at).unwrap_or(&Value::Null);
    let automatable = spec_of(&step.tool)
        .is_some_and(|spec| spec.effect == Effect::Write && spec.auto_allowed)
        && !changes_recipient(step, current);
    let rule = policy.tools.iter().find(|rule| rule.tool == step.tool);
    match rule {
        Some(rule) if automatable => match rule.max_cents {
            Some(max) if total_cents(steps, &step.tool).is_none_or(|total| total > max) => {
                Level::Propose
            }
            _ => rule.level,
        },
        _ => Level::Propose,
    }
}

fn within_day(rule: &ToolPolicy, steps: &[ProposalStepInput], facts: &Facts) -> bool {
    let Some(limit) = rule.max_cents_per_day.or(rule.max_cents) else {
        return true;
    };
    if !steps.iter().any(|step| step.tool == rule.tool) {
        return true;
    }
    let spent = facts.spent_cents.get(&rule.tool).copied().unwrap_or(0);
    total_cents(steps, &rule.tool)
        .and_then(|total| total.checked_add(spent))
        .is_some_and(|sum| sum <= limit)
}

pub fn evaluate_with(
    policy: &AutonomyPolicy,
    steps: &[ProposalStepInput],
    facts: &Facts,
) -> Decision {
    let daily = policy
        .tools
        .iter()
        .all(|rule| within_day(rule, steps, facts));
    let levels: Vec<Level> = steps
        .iter()
        .enumerate()
        .map(|(at, step)| level_of(policy, steps, facts, at, step))
        .collect();
    if facts.untrusted || !daily || levels.is_empty() || levels.contains(&Level::Propose) {
        Decision::Review
    } else if levels.contains(&Level::Notify) {
        Decision::AutoNotify
    } else {
        Decision::Autonomous
    }
}

pub fn evaluate(policy: &AutonomyPolicy, steps: &[ProposalStepInput]) -> Decision {
    evaluate_with(policy, steps, &Facts::default())
}
