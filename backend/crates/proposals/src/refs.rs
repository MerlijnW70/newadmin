use kernel::Code;
use kernel::{AppError, AppResult};
use serde_json::{Map, Value};

pub const STEP: &str = "$step";
pub const POINTER: &str = "$pointer";
pub const INVALID_STEP_REFERENCE: Code = Code::new("invalid_step_reference");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reference<'a> {
    Valid { step: u64, pointer: &'a str },
    Invalid,
}

pub fn reference(map: &Map<String, Value>) -> Option<Reference<'_>> {
    if map.len() != 2 {
        return None;
    }
    let (step, pointer) = (map.get(STEP)?, map.get(POINTER)?);
    Some(match (step.as_u64(), pointer.as_str()) {
        (Some(step), Some(pointer)) if pointer.is_empty() || pointer.starts_with('/') => {
            Reference::Valid { step, pointer }
        }
        _ => Reference::Invalid,
    })
}

pub fn references_are_valid(input: &Value, position: usize) -> bool {
    match input {
        Value::Object(map) => match reference(map) {
            Some(Reference::Valid { step, .. }) => {
                usize::try_from(step).is_ok_and(|step| step < position)
            }
            Some(Reference::Invalid) => false,
            None => map.values().all(|v| references_are_valid(v, position)),
        },
        Value::Array(items) => items.iter().all(|v| references_are_valid(v, position)),
        _ => true,
    }
}

pub fn unresolved(step: u64, pointer: &str) -> AppError {
    AppError::BadRequest {
        code: INVALID_STEP_REFERENCE,
        message: format!("Step reference {step} {pointer:?} does not resolve"),
    }
}

fn lookup(outputs: &[Value], step: u64, pointer: &str) -> AppResult<Value> {
    usize::try_from(step)
        .ok()
        .and_then(|index| outputs.get(index))
        .and_then(|output| output.pointer(pointer))
        .cloned()
        .ok_or_else(|| unresolved(step, pointer))
}

pub fn resolve(input: &Value, outputs: &[Value]) -> AppResult<Value> {
    match input {
        Value::Object(map) => match reference(map) {
            Some(Reference::Valid { step, pointer }) => lookup(outputs, step, pointer),
            Some(Reference::Invalid) => Err(AppError::BadRequest {
                code: INVALID_STEP_REFERENCE,
                message: "Step reference is invalid".into(),
            }),
            None => map
                .iter()
                .map(|(key, value)| Ok((key.clone(), resolve(value, outputs)?)))
                .collect::<AppResult<Map<String, Value>>>()
                .map(Value::Object),
        },
        Value::Array(items) => items
            .iter()
            .map(|item| resolve(item, outputs))
            .collect::<AppResult<Vec<Value>>>()
            .map(Value::Array),
        other => Ok(other.clone()),
    }
}
