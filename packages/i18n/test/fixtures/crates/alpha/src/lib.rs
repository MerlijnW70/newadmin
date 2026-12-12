use crate::nested::codes::SHARED_CODE;

pub const LOCAL_CODE: &str = "local_constant";
pub const STATUS_OPEN: &str = "open";
pub const CONTENT_TYPE: &'static str = "application/xml";
pub const UNUSED_CODE: &str = "unused_constant";

type Spec = (&'static str, &'static str, &'static str);
type Pair = (&'static str, &'static str);

const NAME_SPEC: Spec = ("name", "spec_tuple", "Name is invalid");
const PAIR: Pair = ("pair_first", "pair_second");

pub enum AppError {
    BadRequest { code: &'static str, message: String },
}

pub struct FieldError {
    pub field: String,
    pub code: &'static str,
    pub message: String,
}

pub struct Delivery {
    pub code: Option<String>,
    pub status: &'static str,
}

pub fn variant() -> AppError {
    AppError::BadRequest {
        code: "app_error_variant",
        message: "Bad".into(),
    }
}

pub fn field_constant() -> FieldError {
    FieldError {
        field: "email".into(),
        code: LOCAL_CODE,
        message: "Email is invalid".into(),
    }
}

fn refused(field: &str, code: &'static str, message: &str) -> FieldError {
    FieldError {
        field: field.into(),
        code,
        message: message.into(),
    }
}

pub fn helper_calls() -> Vec<FieldError> {
    vec![
        refused("a", "helper_literal", "Message"),
        refused("b", SHARED_CODE, "Message"),
        refused("c", crate::nested::codes::PATH_CODE, "Message"),
        refused("d", dynamic(), "Message"),
    ]
}

pub struct Errors(Vec<FieldError>);

impl Errors {
    fn push(&mut self, field: String, code: &'static str) {
        self.0.push(refused(&field, code, "Message"));
    }

    fn fill(&mut self) {
        self.push("x".into(), "method_helper");
    }
}

pub enum Refusal {
    First,
    Second,
}

impl Refusal {
    pub fn code(self) -> &'static str {
        match self {
            Refusal::First => "code_method_arm",
            Refusal::Second => Self::ARM_CONSTANT,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Refusal::First => "label_arm",
            Refusal::Second => "label_other",
        }
    }
}

pub enum Currency {
    Eur,
}

impl Currency {
    pub fn code(self) -> &'static str {
        match self {
            Currency::Eur => "EUR",
        }
    }
}

pub fn bindings(error: Refusal) -> AppError {
    let code = match error {
        Refusal::First => "binding_arm",
        Refusal::Second => return variant(),
    };
    let label = "not_a_code";
    let code = "binding_literal";
    let code = dynamic();
    AppError::BadRequest {
        code,
        message: label.into(),
    }
}

pub fn not_codes(error: AppError) -> Delivery {
    let header = CONTENT_TYPE;
    let tool = "documents.create";
    Delivery {
        code: error.code(),
        status: STATUS_OPEN,
    }
}

pub fn lexer_traps() -> AppError {
    let raw = r#"code: "in_raw_string""#;
    let quote = '"';
    let escaped = "say \" code: \"in_escaped_string";
    AppError::BadRequest {
        code: "after_traps",
        message: raw.into(),
    }
}

#[cfg(test)]
mod tests {
    fn sample() -> FieldError {
        FieldError {
            field: "x".into(),
            code: "test_module_only",
            message: "Message".into(),
        }
    }
}

#[cfg(test)]
const PROBE: [&str; 1] = ["probe"];

#[cfg(test)]
const WRAPPED: Pair = make({ 1 }, FieldError { code: "test_tail_only" });

#[cfg(test)]
mod declared;

pub fn after_tests() -> AppError {
    AppError::BadRequest {
        code: "after_test_items",
        message: "Message".into(),
    }
}

pub fn ambiguous() -> AppError {
    AppError::Conflict {
        code: DUPLICATE,
        message: "Message".into(),
    }
}
