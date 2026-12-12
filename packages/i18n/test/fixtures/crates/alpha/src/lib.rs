use kernel::Code;

pub const LOCAL_CODE: Code = Code::new("local_constant");
pub const QUALIFIED: kernel::Code = kernel::Code::new("qualified_path");
pub const STATUS_OPEN: &str = "open";
pub const CONTENT_TYPE: &'static str = "application/xml";
pub const TOOL: &str = "documents.create";
pub const SCOPE: &str = "documents_write";

pub fn variant() -> AppError {
    AppError::BadRequest {
        code: LOCAL_CODE,
        message: "Bad".into(),
    }
}

pub fn not_codes() -> AppError {
    let raw = r#"Code::new("in_raw_string")"#;
    let quote = '"';
    let escaped = "say \" Code::new(\"in_escaped_string\")";
    let named = Other::new("other_constructor");
    let joined = Code::new(PREFIX);
    AppError::BadRequest {
        code: "literal_without_code_new",
        message: raw.into(),
    }
}

pub const AFTER_TRAPS: Code = Code::new("after_traps");

#[cfg(test)]
mod tests {
    const PROBE: Code = Code::new("test_module_only");
}

#[cfg(test)]
const WRAPPED: Code = Code::new("test_item_only");

pub const AFTER_TESTS: Code = Code::new("after_test_items");
