use commands::PERMISSION_DENIED;
use kernel::Code;
use kernel::{AppError, AppResult, FieldError, MembershipRole, role_allows};
use tools::{Effect, ToolSpec, UNKNOWN_TOOL, WRITE_TOOL_REQUIRED, registry};

use crate::model::ProposalStepInput;
use crate::refs::{INVALID_STEP_REFERENCE, references_are_valid};

pub const MAX_SUMMARY_CHARS: usize = 500;
pub const MAX_STEPS: usize = 50;
pub use kernel::codes::INVALID_COUNT;
pub use kernel::codes::INVALID_LENGTH;

fn spec_of(tool: &str) -> Option<&'static ToolSpec> {
    registry().iter().find(|spec| spec.name == tool)
}

fn field(field: String, code: Code, message: &str) -> FieldError {
    FieldError {
        field,
        code,
        detail: None,
        message: message.into(),
    }
}

fn step_errors(position: usize, step: &ProposalStepInput) -> Vec<FieldError> {
    let mut errors = Vec::new();
    let tool = format!("steps[{position}].tool");
    match spec_of(&step.tool) {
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
    if !references_are_valid(&step.input, position) {
        let input = format!("steps[{position}].input");
        let message = "Step reference must point to an earlier step";
        errors.push(field(input, INVALID_STEP_REFERENCE, message));
    }
    errors
}

pub fn validate(summary: &str, steps: &[ProposalStepInput]) -> AppResult<String> {
    let mut errors = Vec::new();
    let summary = summary.trim();
    if !(1..=MAX_SUMMARY_CHARS).contains(&summary.chars().count()) {
        let message = "Summary must be 1 to 500 characters";
        errors.push(field("summary".into(), INVALID_LENGTH, message));
    }
    if !(1..=MAX_STEPS).contains(&steps.len()) {
        let message = "A proposal has 1 to 50 steps";
        errors.push(field("steps".into(), INVALID_COUNT, message));
    }
    for (position, step) in steps.iter().enumerate() {
        errors.extend(step_errors(position, step));
    }
    if errors.is_empty() {
        Ok(summary.to_string())
    } else {
        Err(AppError::Validation { fields: errors })
    }
}

pub fn authorize(role: MembershipRole, steps: &[ProposalStepInput]) -> AppResult<()> {
    let allowed = steps
        .iter()
        .filter_map(|step| spec_of(&step.tool))
        .all(|spec| role_allows(role, spec.permission));
    if allowed {
        Ok(())
    } else {
        Err(AppError::Denied {
            code: PERMISSION_DENIED,
        })
    }
}
