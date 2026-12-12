use ai::{Message, MessagesRequest, ToolDef};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use inbox::DocumentFields;
use inbox::sniff::{JPEG_TYPE, PDF_TYPE, PNG_TYPE};
use kernel::{AppError, AppResult};
use serde_json::{Value, json};
use tools::input_schema;

pub const TOOL_NAME: &str = "record_fields";
pub const TOOL_DESCRIPTION: &str =
    "Record the fields read from the purchase invoice or receipt, exactly once.";
pub const SYSTEM: &str = "You read one purchase invoice or receipt and call the tool \
     record_fields exactly once with its fields. All amounts are integer cents, never decimals \
     or strings. All dates are ISO dates in the form YYYY-MM-DD. kind is invoice or \
     credit_note. Never invent a value: leave optional fields empty when they are absent from \
     the document.";
pub const USER_TEXT: &str = "Read this document and call record_fields once.";

pub fn file_block(content_type: &str, bytes: &[u8]) -> AppResult<Value> {
    let data = STANDARD.encode(bytes);
    let source = json!({ "type": "base64", "media_type": content_type, "data": data });
    match content_type {
        PDF_TYPE => Ok(json!({ "type": "document", "source": source })),
        PNG_TYPE | JPEG_TYPE => Ok(json!({ "type": "image", "source": source })),
        _ => Err(AppError::UnsupportedMediaType),
    }
}

pub fn tool() -> ToolDef {
    ToolDef {
        name: TOOL_NAME.to_string(),
        description: TOOL_DESCRIPTION.to_string(),
        input_schema: input_schema::<DocumentFields>(),
    }
}

pub fn request(model: &str, max_tokens: u32, file: Value) -> MessagesRequest {
    MessagesRequest {
        model: model.to_string(),
        max_tokens,
        system: SYSTEM.to_string(),
        messages: vec![Message {
            role: "user".into(),
            content: vec![file, json!({ "type": "text", "text": USER_TEXT })],
        }],
        tools: vec![tool()],
    }
}
