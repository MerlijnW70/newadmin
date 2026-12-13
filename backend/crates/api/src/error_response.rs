use std::any::Any;

use axum::Json;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use kernel::{AppError, FieldError};
use serde::Serialize;
use utoipa::ToSchema;

use crate::RequestId;
use crate::extract::invalid_body;
use crate::idempotency::IDEMPOTENT_REPLAYED;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError(pub AppError);

impl From<AppError> for ApiError {
    fn from(error: AppError) -> Self {
        ApiError(error)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ErrorResponse {
    pub error: ErrorDetail,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ErrorDetail {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub audit_id: Option<i64>,
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub fields: Option<Vec<FieldErrorBody>>,
    pub message: String,
    pub request_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct FieldErrorBody {
    pub code: String,
    pub field: String,
    pub message: String,
}

impl From<&FieldError> for FieldErrorBody {
    fn from(field: &FieldError) -> Self {
        FieldErrorBody {
            code: field.wire_code(),
            field: field.field.clone(),
            message: field.message.clone(),
        }
    }
}

#[derive(Clone)]
struct PendingError(AppError);

#[derive(Clone, Copy)]
struct Rendered;

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut response = status_of(&self.0).into_response();
        response.extensions_mut().insert(PendingError(self.0));
        response
    }
}

pub fn status_of(error: &AppError) -> StatusCode {
    StatusCode::from_u16(error.status_code()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
}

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
        AppError::RateLimited | AppError::LimitReached { .. } => "Too many requests".into(),
        AppError::Timeout => "Request timed out".into(),
        AppError::Unavailable | AppError::ServiceUnavailable { .. } => "Service unavailable".into(),
        AppError::Internal(_) => "Internal server error".into(),
    }
}

pub fn error_body(error: &AppError, request_id: &str) -> ErrorResponse {
    let fields = match error {
        AppError::Validation { fields } => Some(fields.iter().map(FieldErrorBody::from).collect()),
        _ => None,
    };
    ErrorResponse {
        error: ErrorDetail {
            audit_id: None,
            code: error.code().to_string(),
            fields,
            message: public_message(error),
            request_id: request_id.to_string(),
        },
    }
}

pub fn mark_rendered(mut response: Response) -> Response {
    response.extensions_mut().insert(Rendered);
    response
}

fn json_response(status: StatusCode, body: ErrorResponse) -> Response {
    mark_rendered((status, Json(body)).into_response())
}

pub fn render_error(error: &AppError, request_id: &str) -> Response {
    if let AppError::Internal(detail) = error {
        tracing::error!(request_id = %request_id, error = %detail, "internal error");
    }
    json_response(status_of(error), error_body(error, request_id))
}

pub fn method_not_allowed_body(request_id: &str) -> ErrorResponse {
    ErrorResponse {
        error: ErrorDetail {
            audit_id: None,
            code: crate::codes::METHOD_NOT_ALLOWED.to_string(),
            fields: None,
            message: "Method not allowed".to_string(),
            request_id: request_id.to_string(),
        },
    }
}

pub fn method_not_allowed(request_id: &str) -> Response {
    json_response(
        StatusCode::METHOD_NOT_ALLOWED,
        method_not_allowed_body(request_id),
    )
}

pub async fn render_errors(request: Request, next: Next) -> Response {
    let request_id = request
        .extensions()
        .get::<RequestId>()
        .map(|id| id.as_str().to_owned())
        .unwrap_or_default();
    let mut response = next.run(request).await;
    if response.headers().contains_key(IDEMPOTENT_REPLAYED)
        || response.extensions().get::<Rendered>().is_some()
    {
        return response;
    }
    if let Some(PendingError(error)) = response.extensions_mut().remove::<PendingError>() {
        return render_error(&error, &request_id);
    }
    match response.status() {
        StatusCode::NOT_FOUND => render_error(&AppError::NotFound, &request_id),
        StatusCode::METHOD_NOT_ALLOWED => method_not_allowed(&request_id),
        StatusCode::REQUEST_TIMEOUT => render_error(&AppError::Timeout, &request_id),
        StatusCode::PAYLOAD_TOO_LARGE => render_error(&AppError::PayloadTooLarge, &request_id),
        StatusCode::UNSUPPORTED_MEDIA_TYPE => {
            render_error(&AppError::UnsupportedMediaType, &request_id)
        }
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY => {
            render_error(&invalid_body(), &request_id)
        }
        _ => response,
    }
}

pub fn panic_response(_panic: Box<dyn Any + Send + 'static>) -> Response {
    ApiError(AppError::Internal("handler panicked".into())).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codes::CSRF_FAILED;
    use auth::codes::{MFA_CODE_INVALID, MFA_UNAVAILABLE};
    use inbox::upload::FILE_TYPE_UNSUPPORTED;
    use kernel::Code;
    use kernel::codes::REQUIRED;
    use oauth::OAUTH_REQUEST_EXPIRED;
    use serde_json::{Value, json};

    const BAD_INPUT: Code = Code::new("bad_input");
    const TAKEN: Code = Code::new("taken");
    const UNREADABLE: Code = Code::new("unreadable");

    fn value_of(body: &ErrorResponse) -> Value {
        serde_json::to_value(body).unwrap()
    }

    #[test]
    fn every_variant_has_a_fixed_public_message() {
        let cases = [
            (
                AppError::BadRequest {
                    code: BAD_INPUT,
                    message: "Given text".into(),
                },
                "Given text",
            ),
            (AppError::Validation { fields: vec![] }, "Validation failed"),
            (AppError::Unauthorized, "Authentication required"),
            (
                AppError::Unauthenticated {
                    code: MFA_CODE_INVALID,
                },
                "Authentication required",
            ),
            (AppError::Forbidden, "Access denied"),
            (AppError::Denied { code: CSRF_FAILED }, "Access denied"),
            (AppError::NotFound, "Resource not found"),
            (
                AppError::Gone {
                    code: OAUTH_REQUEST_EXPIRED,
                },
                "Resource is gone",
            ),
            (
                AppError::Conflict {
                    code: TAKEN,
                    message: "Already taken".into(),
                },
                "Already taken",
            ),
            (
                AppError::Unprocessable {
                    code: UNREADABLE,
                    message: "Could not read".into(),
                },
                "Could not read",
            ),
            (AppError::PayloadTooLarge, "Request body too large"),
            (AppError::UnsupportedMediaType, "Unsupported media type"),
            (
                AppError::Unsupported {
                    code: FILE_TYPE_UNSUPPORTED,
                },
                "Unsupported media type",
            ),
            (AppError::RateLimited, "Too many requests"),
            (
                AppError::LimitReached {
                    code: kernel::codes::AI_BUDGET_EXHAUSTED,
                },
                "Too many requests",
            ),
            (AppError::Timeout, "Request timed out"),
            (AppError::Unavailable, "Service unavailable"),
            (
                AppError::ServiceUnavailable {
                    code: MFA_UNAVAILABLE,
                },
                "Service unavailable",
            ),
            (AppError::Internal("secret".into()), "Internal server error"),
        ];
        for (error, message) in cases {
            assert_eq!(public_message(&error), message, "{error:?}");
            let body = value_of(&error_body(&error, "rid-1"));
            assert_eq!(body["error"]["message"], message);
            assert_eq!(body["error"]["code"], error.code().as_str());
            assert_eq!(body["error"]["request_id"], "rid-1");
            let has_fields = body["error"].get("fields").is_some();
            assert_eq!(has_fields, matches!(error, AppError::Validation { .. }));
            assert_eq!(status_of(&error).as_u16(), error.status_code());
        }
    }

    #[test]
    fn validation_errors_list_their_fields() {
        let error = AppError::Validation {
            fields: vec![FieldError {
                field: "email".into(),
                code: REQUIRED,
                detail: None,
                message: "Email is required".into(),
            }],
        };
        assert_eq!(
            value_of(&error_body(&error, "rid-2")),
            json!({ "error": {
                "code": "validation_failed",
                "message": "Validation failed",
                "request_id": "rid-2",
                "fields": [{ "field": "email", "code": "required", "message": "Email is required" }],
            }})
        );
    }

    #[test]
    fn error_bodies_keep_their_exact_bytes() {
        let error = AppError::Validation {
            fields: vec![FieldError {
                field: "email".into(),
                code: REQUIRED,
                detail: None,
                message: "Email is required".into(),
            }],
        };
        assert_eq!(
            serde_json::to_string(&error_body(&error, "rid-3")).unwrap(),
            r#"{"error":{"code":"validation_failed","fields":[{"code":"required","field":"email","message":"Email is required"}],"message":"Validation failed","request_id":"rid-3"}}"#
        );
        assert_eq!(
            serde_json::to_string(&error_body(&AppError::NotFound, "rid-4")).unwrap(),
            r#"{"error":{"code":"not_found","message":"Resource not found","request_id":"rid-4"}}"#
        );
        assert_eq!(
            serde_json::to_string(&method_not_allowed_body("rid-5")).unwrap(),
            r#"{"error":{"code":"method_not_allowed","message":"Method not allowed","request_id":"rid-5"}}"#
        );
    }

    #[test]
    fn gone_renders_410_with_its_own_code() {
        let gone = AppError::Gone {
            code: OAUTH_REQUEST_EXPIRED,
        };
        assert_eq!(status_of(&gone), StatusCode::GONE);
        assert_eq!(
            serde_json::to_string(&error_body(&gone, "rid-6")).unwrap(),
            r#"{"error":{"code":"oauth_request_expired","message":"Resource is gone","request_id":"rid-6"}}"#
        );
        let response = render_error(&gone, "rid-6");
        assert_eq!(response.status(), StatusCode::GONE);
    }

    #[test]
    fn api_error_converts_from_app_error() {
        assert_eq!(
            ApiError::from(AppError::Forbidden),
            ApiError(AppError::Forbidden)
        );
    }
}
