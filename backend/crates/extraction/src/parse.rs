use inbox::DocumentFields;
use inbox::checks::check;
use inbox::record::validate;
use kernel::AppError;
use kernel::Code;
use serde_json::Value;

use crate::prompt::TOOL_NAME;

pub const NO_TOOL_CALL: &str = "no record_fields tool call";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed {
    Valid {
        fields: Box<DocumentFields>,
        failures: Vec<Code>,
    },
    Invalid(String),
}

pub fn hard_reason(error: &AppError) -> String {
    match error {
        AppError::Validation { fields } => {
            let found: Vec<String> = fields
                .iter()
                .map(|field| format!("{} {}", field.field, field.code))
                .collect();
            format!("hard validation failed: {}", found.join(", "))
        }
        other => other.to_string(),
    }
}

pub fn parse(content: &[Value]) -> Parsed {
    let call = content
        .iter()
        .find(|block| block["type"] == "tool_use" && block["name"] == TOOL_NAME);
    let Some(call) = call else {
        return Parsed::Invalid(NO_TOOL_CALL.to_string());
    };
    let fields: DocumentFields = match serde_json::from_value(call["input"].clone()) {
        Ok(fields) => fields,
        Err(error) => return Parsed::Invalid(format!("bad JSON: {error}")),
    };
    if let Err(error) = validate(&fields) {
        return Parsed::Invalid(hard_reason(&error));
    }
    let failures = check(&fields);
    Parsed::Valid {
        fields: Box::new(fields),
        failures,
    }
}
