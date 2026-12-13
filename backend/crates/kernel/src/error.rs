use crate::Code;
use crate::codes;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldError {
    pub field: String,
    pub code: Code,
    pub detail: Option<&'static str>,
    pub message: String,
}

impl FieldError {
    pub fn new(field: impl Into<String>, code: Code, message: impl Into<String>) -> FieldError {
        FieldError {
            field: field.into(),
            code,
            detail: None,
            message: message.into(),
        }
    }

    pub fn with_detail(
        field: impl Into<String>,
        code: Code,
        detail: &'static str,
        message: impl Into<String>,
    ) -> FieldError {
        FieldError {
            detail: Some(detail),
            ..FieldError::new(field, code, message)
        }
    }

    pub fn wire_code(&self) -> String {
        match self.detail {
            Some(detail) => format!("{}:{detail}", self.code),
            None => self.code.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AppError {
    #[error("bad request: {message}")]
    BadRequest { code: Code, message: String },
    #[error("validation failed")]
    Validation { fields: Vec<FieldError> },
    #[error("unauthorized")]
    Unauthorized,
    #[error("unauthenticated: {code}")]
    Unauthenticated { code: Code },
    #[error("forbidden")]
    Forbidden,
    #[error("denied: {code}")]
    Denied { code: Code },
    #[error("not found")]
    NotFound,
    #[error("gone: {code}")]
    Gone { code: Code },
    #[error("conflict: {message}")]
    Conflict { code: Code, message: String },
    #[error("unprocessable: {message}")]
    Unprocessable { code: Code, message: String },
    #[error("payload too large")]
    PayloadTooLarge,
    #[error("unsupported media type")]
    UnsupportedMediaType,
    #[error("unsupported: {code}")]
    Unsupported { code: Code },
    #[error("rate limited")]
    RateLimited,
    #[error("limit reached: {code}")]
    LimitReached { code: Code },
    #[error("timeout")]
    Timeout,
    #[error("service unavailable")]
    Unavailable,
    #[error("service unavailable: {code}")]
    ServiceUnavailable { code: Code },
    #[error("internal error: {0}")]
    Internal(String),
}

impl AppError {
    pub fn invalid(field: impl Into<String>, code: Code, message: impl Into<String>) -> AppError {
        AppError::Validation {
            fields: vec![FieldError::new(field, code, message)],
        }
    }

    pub fn stale_version(noun: &str) -> AppError {
        AppError::Conflict {
            code: codes::STALE_VERSION,
            message: format!("The {noun} was changed by someone else"),
        }
    }

    pub fn status_code(&self) -> u16 {
        match self {
            AppError::BadRequest { .. } => 400,
            AppError::Validation { .. } => 422,
            AppError::Unauthorized | AppError::Unauthenticated { .. } => 401,
            AppError::Forbidden | AppError::Denied { .. } => 403,
            AppError::NotFound => 404,
            AppError::Gone { .. } => 410,
            AppError::Conflict { .. } => 409,
            AppError::Unprocessable { .. } => 422,
            AppError::PayloadTooLarge => 413,
            AppError::UnsupportedMediaType | AppError::Unsupported { .. } => 415,
            AppError::RateLimited | AppError::LimitReached { .. } => 429,
            AppError::Timeout => 408,
            AppError::Unavailable | AppError::ServiceUnavailable { .. } => 503,
            AppError::Internal(_) => 500,
        }
    }

    pub fn code(&self) -> Code {
        match self {
            AppError::BadRequest { code, .. }
            | AppError::Conflict { code, .. }
            | AppError::Unprocessable { code, .. }
            | AppError::Denied { code }
            | AppError::Unauthenticated { code }
            | AppError::Gone { code }
            | AppError::Unsupported { code }
            | AppError::ServiceUnavailable { code }
            | AppError::LimitReached { code } => *code,
            AppError::Validation { .. } => codes::VALIDATION_FAILED,
            AppError::Unauthorized => codes::UNAUTHORIZED,
            AppError::Forbidden => codes::FORBIDDEN,
            AppError::NotFound => codes::NOT_FOUND,
            AppError::PayloadTooLarge => codes::PAYLOAD_TOO_LARGE,
            AppError::UnsupportedMediaType => codes::UNSUPPORTED_MEDIA_TYPE,
            AppError::RateLimited => codes::RATE_LIMITED,
            AppError::Timeout => codes::TIMEOUT,
            AppError::Unavailable => codes::UNAVAILABLE,
            AppError::Internal(_) => codes::INTERNAL,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codes::REQUIRED;

    const BAD_INPUT: Code = Code::new("bad_input");
    const MFA_CODE_INVALID: Code = Code::new("mfa_code_invalid");
    const CSRF_FAILED: Code = Code::new("csrf_failed");
    const REQUEST_EXPIRED: Code = Code::new("oauth_request_expired");
    const EMAIL_TAKEN: Code = Code::new("email_taken");
    const EXTRACTION_FAILED: Code = Code::new("inbox_extraction_failed");
    const FILE_TYPE_UNSUPPORTED: Code = Code::new("inbox_file_type_unsupported");
    const MFA_UNAVAILABLE: Code = Code::new("mfa_unavailable");
    const BUDGET: Code = Code::new("ai_budget_exhausted");

    fn all() -> Vec<(AppError, u16, &'static str)> {
        vec![
            (
                AppError::BadRequest {
                    code: BAD_INPUT,
                    message: "Bad input".into(),
                },
                400,
                "bad_input",
            ),
            (
                AppError::Validation {
                    fields: vec![FieldError {
                        field: "email".into(),
                        code: REQUIRED,
                        detail: None,
                        message: "Email is required".into(),
                    }],
                },
                422,
                "validation_failed",
            ),
            (AppError::Unauthorized, 401, "unauthorized"),
            (
                AppError::Unauthenticated {
                    code: MFA_CODE_INVALID,
                },
                401,
                "mfa_code_invalid",
            ),
            (AppError::Forbidden, 403, "forbidden"),
            (AppError::Denied { code: CSRF_FAILED }, 403, "csrf_failed"),
            (AppError::NotFound, 404, "not_found"),
            (
                AppError::Gone {
                    code: REQUEST_EXPIRED,
                },
                410,
                "oauth_request_expired",
            ),
            (
                AppError::Conflict {
                    code: EMAIL_TAKEN,
                    message: "Email taken".into(),
                },
                409,
                "email_taken",
            ),
            (
                AppError::Unprocessable {
                    code: EXTRACTION_FAILED,
                    message: "Unreadable".into(),
                },
                422,
                "inbox_extraction_failed",
            ),
            (AppError::PayloadTooLarge, 413, "payload_too_large"),
            (
                AppError::UnsupportedMediaType,
                415,
                "unsupported_media_type",
            ),
            (
                AppError::Unsupported {
                    code: FILE_TYPE_UNSUPPORTED,
                },
                415,
                "inbox_file_type_unsupported",
            ),
            (AppError::RateLimited, 429, "rate_limited"),
            (
                AppError::LimitReached { code: BUDGET },
                429,
                "ai_budget_exhausted",
            ),
            (AppError::Timeout, 408, "timeout"),
            (AppError::Unavailable, 503, "unavailable"),
            (
                AppError::ServiceUnavailable {
                    code: MFA_UNAVAILABLE,
                },
                503,
                "mfa_unavailable",
            ),
            (AppError::Internal("boom".into()), 500, "internal"),
        ]
    }

    #[test]
    fn every_variant_has_its_status_code() {
        for (error, status, _) in all() {
            assert_eq!(error.status_code(), status, "{error:?}");
        }
    }

    #[test]
    fn every_variant_has_its_code() {
        for (error, _, code) in all() {
            assert_eq!(error.code(), code, "{error:?}");
        }
    }

    #[test]
    fn a_field_code_renders_its_detail_after_a_colon() {
        let mut field = FieldError {
            field: "file".into(),
            code: REQUIRED,
            detail: None,
            message: "Missing".into(),
        };
        assert_eq!(field.wire_code(), "required");
        field.detail = Some("Klant land");
        assert_eq!(field.wire_code(), "required:Klant land");
    }

    #[test]
    fn result_alias_carries_app_error() {
        let result: crate::AppResult<u8> = Err(AppError::NotFound);
        assert_eq!(result, Err(AppError::NotFound));
    }
}
