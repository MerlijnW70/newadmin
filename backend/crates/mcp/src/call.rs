use commands::{AuditTrail, execute_with};
use kernel::{AppError, AppResult};
use proposals::model::{APPLIED, Origin};
use proposals::{CreateProposal, Proposal, ProposalStepInput, settle};
use serde_json::{Map, Value, json};
use tools::dispatch::dispatch_with;
use tools::{Effect, ToolSpec, registry};

use crate::Session;
use crate::jsonrpc::{INVALID_PARAMS, RpcError};

pub const UNKNOWN_TOOL: RpcError = RpcError {
    code: INVALID_PARAMS,
    message: "unknown tool",
};

pub fn public_message(error: &AppError) -> String {
    match error {
        AppError::BadRequest { message, .. }
        | AppError::Conflict { message, .. }
        | AppError::Unprocessable { message, .. } => message.clone(),
        AppError::Validation { .. } => "Validation failed".into(),
        AppError::Unauthorized | AppError::Unauthenticated { .. } => {
            "Authentication required".into()
        }
        AppError::Forbidden | AppError::Denied { .. } => "Access denied".into(),
        AppError::NotFound => "Resource not found".into(),
        AppError::Gone { .. } => "Resource is gone".into(),
        AppError::PayloadTooLarge => "Request body too large".into(),
        AppError::UnsupportedMediaType | AppError::Unsupported { .. } => {
            "Unsupported media type".into()
        }
        AppError::RateLimited => "Too many requests".into(),
        AppError::Timeout => "Request timed out".into(),
        AppError::Unavailable | AppError::ServiceUnavailable { .. } => "Service unavailable".into(),
        AppError::Internal(_) => "Internal server error".into(),
    }
}

pub fn text_result(body: &Value, is_error: bool) -> Value {
    json!({
        "content": [{ "type": "text", "text": body.to_string() }],
        "isError": is_error,
    })
}

pub fn output_result(output: Value) -> Value {
    let mut result = text_result(&output, false);
    result["structuredContent"] = match output {
        Value::Object(_) => output,
        other => json!({ "items": other }),
    };
    result
}

pub fn error_result(error: &AppError) -> Value {
    if let AppError::Internal(detail) = error {
        tracing::error!(error = %detail, "mcp tool call failed");
    }
    let mut body = json!({ "code": error.code(), "message": public_message(error) });
    if let AppError::Validation { fields } = error {
        let fields: Vec<Value> = fields
            .iter()
            .map(|f| json!({ "field": f.field, "code": f.wire_code(), "message": f.message }))
            .collect();
        body["fields"] = Value::Array(fields);
    }
    text_result(&body, true)
}

pub fn proposal_output(proposal: &Proposal) -> Value {
    let mut output = json!({
        "proposal_id": proposal.id,
        "status": proposal.status,
        "approval": proposal.approval,
    });
    if proposal.status == APPLIED {
        let outputs: Vec<Value> = proposal
            .steps
            .iter()
            .filter_map(|step| step.output.clone())
            .collect();
        output["outputs"] = Value::Array(outputs);
    }
    output
}

pub fn summary(tool: &str, grant: &str) -> String {
    format!("{tool} via {grant}")
}

fn trail(session: &Session<'_>) -> AuditTrail {
    AuditTrail {
        agent_grant: Some(session.principal.grant_id),
        ..AuditTrail::default()
    }
}

async fn read(session: &Session<'_>, spec: &ToolSpec, arguments: Value) -> AppResult<Value> {
    let agent = session.principal;
    let trail = trail(session);
    let (db, actor) = (session.db, agent.actor());
    dispatch_with(
        db,
        actor,
        agent.tenant,
        agent.role,
        spec.name,
        arguments,
        &trail,
    )
    .await
}

async fn write(session: &Session<'_>, spec: &ToolSpec, arguments: Value) -> AppResult<Value> {
    let agent = session.principal;
    let command = CreateProposal {
        summary: summary(spec.name, &agent.name),
        steps: vec![ProposalStepInput {
            tool: spec.name.to_string(),
            input: arguments,
        }],
        rationale: None,
        origin: Origin::Mcp,
        model: None,
        usage_id: None,
    };
    let (db, actor) = (session.db, agent.actor());
    let created = execute_with(db, actor, agent.tenant, agent.role, trail(session), command);
    let created = created.await?;
    let settled = settle(db, agent.user, agent.tenant, agent.role, created.id).await?;
    Ok(proposal_output(&settled))
}

pub fn arguments(params: &Map<String, Value>) -> Result<Value, RpcError> {
    match params.get("arguments") {
        None => Ok(Value::Object(Map::new())),
        Some(arguments @ Value::Object(_)) => Ok(arguments.clone()),
        Some(_) => Err(RpcError::INVALID_PARAMS),
    }
}

pub fn allowed_spec(session: &Session<'_>, name: &str) -> Result<&'static ToolSpec, RpcError> {
    registry()
        .iter()
        .find(|spec| spec.name == name)
        .filter(|spec| session.principal.allows(spec))
        .ok_or(UNKNOWN_TOOL)
}

pub async fn call(session: &Session<'_>, params: Option<&Value>) -> Result<Value, RpcError> {
    let params = params
        .and_then(Value::as_object)
        .ok_or(RpcError::INVALID_PARAMS)?;
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or(RpcError::INVALID_PARAMS)?;
    let arguments = arguments(params)?;
    let spec = allowed_spec(session, name)?;
    let outcome = match spec.effect {
        Effect::Read => read(session, spec, arguments).await,
        Effect::Write => write(session, spec, arguments).await,
    };
    Ok(match outcome {
        Ok(output) => output_result(output),
        Err(error) => error_result(&error),
    })
}

#[cfg(test)]
mod tests {
    use kernel::FieldError;

    use super::*;
    use kernel::Code;

    const X: Code = Code::new("x");
    const FILE_TYPE_UNSUPPORTED: Code = Code::new("inbox_file_type_unsupported");
    use kernel::codes::REQUIRED;

    fn keys(value: &Value) -> Vec<&str> {
        let mut keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort();
        keys
    }

    fn text_of(result: &Value) -> Value {
        let content = result["content"].as_array().unwrap();
        assert_eq!(content.len(), 1);
        assert_eq!(content[0]["type"], "text");
        serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap()
    }

    #[test]
    fn r4_outputs_that_are_not_objects_are_wrapped_in_items() {
        let array = output_result(json!([{ "a": 1 }, 2]));
        let expected = json!({
            "content": [{ "type": "text", "text": "[{\"a\":1},2]" }],
            "structuredContent": { "items": [{ "a": 1 }, 2] },
            "isError": false,
        });
        assert_eq!(array, expected);
        let object = output_result(json!({ "items": [], "next_cursor": null }));
        assert_eq!(
            object["structuredContent"],
            json!({ "items": [], "next_cursor": null })
        );
        assert_eq!(
            object["content"][0]["text"],
            "{\"items\":[],\"next_cursor\":null}"
        );
    }

    #[test]
    fn r4_error_results_never_show_internal_details() {
        let internal = error_result(&AppError::Internal("db password leaked".into()));
        assert_eq!(keys(&internal), ["content", "isError"]);
        assert_eq!(internal["isError"], true);
        let body = text_of(&internal);
        assert_eq!(
            body,
            json!({ "code": "internal", "message": "Internal server error" })
        );
        let validation = AppError::Validation {
            fields: vec![
                FieldError {
                    field: "name".into(),
                    code: REQUIRED,
                    detail: None,
                    message: "Name is required".into(),
                },
                FieldError {
                    field: "file".into(),
                    code: REQUIRED,
                    detail: Some("Datum"),
                    message: "Datum is required".into(),
                },
            ],
        };
        let body = text_of(&error_result(&validation));
        let expected = json!({
            "code": "validation_failed",
            "message": "Validation failed",
            "fields": [
                { "field": "name", "code": "required", "message": "Name is required" },
                { "field": "file", "code": "required:Datum", "message": "Datum is required" },
            ],
        });
        assert_eq!(body, expected);
    }

    #[test]
    fn r4_public_messages_are_fixed_english_texts() {
        let cases = [
            (
                AppError::BadRequest {
                    code: X,
                    message: "Bad input".into(),
                },
                "Bad input",
            ),
            (
                AppError::Conflict {
                    code: X,
                    message: "Taken".into(),
                },
                "Taken",
            ),
            (
                AppError::Unprocessable {
                    code: X,
                    message: "Unreadable".into(),
                },
                "Unreadable",
            ),
            (AppError::Validation { fields: vec![] }, "Validation failed"),
            (AppError::Unauthorized, "Authentication required"),
            (
                AppError::Unauthenticated { code: X },
                "Authentication required",
            ),
            (AppError::Forbidden, "Access denied"),
            (AppError::Denied { code: X }, "Access denied"),
            (AppError::NotFound, "Resource not found"),
            (AppError::Gone { code: X }, "Resource is gone"),
            (AppError::PayloadTooLarge, "Request body too large"),
            (AppError::UnsupportedMediaType, "Unsupported media type"),
            (
                AppError::Unsupported {
                    code: FILE_TYPE_UNSUPPORTED,
                },
                "Unsupported media type",
            ),
            (AppError::RateLimited, "Too many requests"),
            (AppError::Timeout, "Request timed out"),
            (AppError::Unavailable, "Service unavailable"),
            (
                AppError::ServiceUnavailable { code: X },
                "Service unavailable",
            ),
            (
                AppError::Internal("secret detail".into()),
                "Internal server error",
            ),
        ];
        for (error, message) in cases {
            assert_eq!(public_message(&error), message, "{error:?}");
        }
    }

    #[test]
    fn r4_the_summary_names_the_tool_and_the_grant() {
        assert_eq!(
            summary("clients.create", "Fictional agent"),
            "clients.create via Fictional agent"
        );
    }
}
