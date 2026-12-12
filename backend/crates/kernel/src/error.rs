#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldError {
    pub field: String,
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AppError {
    #[error("bad request: {message}")]
    BadRequest { code: &'static str, message: String },
    #[error("validation failed")]
    Validation { fields: Vec<FieldError> },
    #[error("unauthorized")]
    Unauthorized,
    #[error("unauthenticated: {code}")]
    Unauthenticated { code: &'static str },
    #[error("forbidden")]
    Forbidden,
    #[error("denied: {code}")]
    Denied { code: &'static str },
    #[error("not found")]
    NotFound,
    #[error("gone: {code}")]
    Gone { code: &'static str },
    #[error("conflict: {message}")]
    Conflict { code: &'static str, message: String },
    #[error("unprocessable: {message}")]
    Unprocessable { code: &'static str, message: String },
    #[error("payload too large")]
    PayloadTooLarge,
    #[error("unsupported media type")]
    UnsupportedMediaType,
    #[error("unsupported: {code}")]
    Unsupported { code: &'static str },
    #[error("rate limited")]
    RateLimited,
    #[error("timeout")]
    Timeout,
    #[error("service unavailable")]
    Unavailable,
    #[error("service unavailable: {code}")]
    ServiceUnavailable { code: &'static str },
    #[error("internal error: {0}")]
    Internal(String),
}

impl AppError {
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
            AppError::RateLimited => 429,
            AppError::Timeout => 408,
            AppError::Unavailable | AppError::ServiceUnavailable { .. } => 503,
            AppError::Internal(_) => 500,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            AppError::BadRequest { code, .. }
            | AppError::Conflict { code, .. }
            | AppError::Unprocessable { code, .. }
            | AppError::Denied { code }
            | AppError::Unauthenticated { code }
            | AppError::Gone { code }
            | AppError::Unsupported { code }
            | AppError::ServiceUnavailable { code } => code,
            AppError::Validation { .. } => "validation_failed",
            AppError::Unauthorized => "unauthorized",
            AppError::Forbidden => "forbidden",
            AppError::NotFound => "not_found",
            AppError::PayloadTooLarge => "payload_too_large",
            AppError::UnsupportedMediaType => "unsupported_media_type",
            AppError::RateLimited => "rate_limited",
            AppError::Timeout => "timeout",
            AppError::Unavailable => "unavailable",
            AppError::Internal(_) => "internal",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<(AppError, u16, &'static str)> {
        vec![
            (
                AppError::BadRequest {
                    code: "bad_input",
                    message: "Bad input".into(),
                },
                400,
                "bad_input",
            ),
            (
                AppError::Validation {
                    fields: vec![FieldError {
                        field: "email".into(),
                        code: "required",
                        message: "Email is required".into(),
                    }],
                },
                422,
                "validation_failed",
            ),
            (AppError::Unauthorized, 401, "unauthorized"),
            (
                AppError::Unauthenticated {
                    code: "mfa_code_invalid",
                },
                401,
                "mfa_code_invalid",
            ),
            (AppError::Forbidden, 403, "forbidden"),
            (
                AppError::Denied {
                    code: "csrf_failed",
                },
                403,
                "csrf_failed",
            ),
            (AppError::NotFound, 404, "not_found"),
            (
                AppError::Gone {
                    code: "oauth_request_expired",
                },
                410,
                "oauth_request_expired",
            ),
            (
                AppError::Conflict {
                    code: "email_taken",
                    message: "Email taken".into(),
                },
                409,
                "email_taken",
            ),
            (
                AppError::Unprocessable {
                    code: "inbox_extraction_failed",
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
                    code: "inbox_file_type_unsupported",
                },
                415,
                "inbox_file_type_unsupported",
            ),
            (AppError::RateLimited, 429, "rate_limited"),
            (AppError::Timeout, 408, "timeout"),
            (AppError::Unavailable, 503, "unavailable"),
            (
                AppError::ServiceUnavailable {
                    code: "mfa_unavailable",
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
    fn result_alias_carries_app_error() {
        let result: crate::AppResult<u8> = Err(AppError::NotFound);
        assert_eq!(result, Err(AppError::NotFound));
    }
}
