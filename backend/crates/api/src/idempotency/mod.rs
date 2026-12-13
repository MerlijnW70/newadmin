pub mod middleware;
pub mod store;

use axum::Json;
use axum::http::{HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};
use kernel::Code;
use sha2::{Digest, Sha256};

use crate::codes::{
    IDEMPOTENCY_KEY_INVALID, IDEMPOTENCY_KEY_REUSED, IDEMPOTENCY_NOT_SUPPORTED,
    IDEMPOTENCY_OUTCOME_UNKNOWN, IDEMPOTENCY_REPLAY_UNAVAILABLE,
};
use crate::error_response::{ErrorDetail, ErrorResponse, mark_rendered};

pub use middleware::{Idempotency, guard};

pub const IDEMPOTENCY_KEY: HeaderName = HeaderName::from_static("idempotency-key");
pub const IDEMPOTENT_REPLAYED: HeaderName = HeaderName::from_static("idempotent-replayed");
pub const MAX_KEY_LEN: usize = 255;
pub const MAX_STORED_BODY: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NotSupported,
    KeyInvalid,
    KeyReused,
    InProgress,
    OutcomeUnknown(Option<i64>),
    ReplayUnavailable,
}

impl Refusal {
    pub fn status(self) -> StatusCode {
        match self {
            Refusal::NotSupported | Refusal::KeyInvalid => StatusCode::BAD_REQUEST,
            Refusal::KeyReused => StatusCode::UNPROCESSABLE_ENTITY,
            Refusal::InProgress | Refusal::OutcomeUnknown(_) | Refusal::ReplayUnavailable => {
                StatusCode::CONFLICT
            }
        }
    }

    pub fn code(self) -> Code {
        match self {
            Refusal::NotSupported => IDEMPOTENCY_NOT_SUPPORTED,
            Refusal::KeyInvalid => IDEMPOTENCY_KEY_INVALID,
            Refusal::KeyReused => IDEMPOTENCY_KEY_REUSED,
            Refusal::InProgress => commands::idempotency::IN_PROGRESS,
            Refusal::OutcomeUnknown(_) => IDEMPOTENCY_OUTCOME_UNKNOWN,
            Refusal::ReplayUnavailable => IDEMPOTENCY_REPLAY_UNAVAILABLE,
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Refusal::NotSupported => "Idempotency keys are not supported on this route",
            Refusal::KeyInvalid => "The idempotency key must be 1 to 255 visible ASCII characters",
            Refusal::KeyReused => "The idempotency key was used for a different request",
            Refusal::InProgress => "A request with this idempotency key is still in progress",
            Refusal::OutcomeUnknown(_) => "The outcome of the earlier request is unknown",
            Refusal::ReplayUnavailable => "The stored response is too large to replay",
        }
    }

    pub fn render(self, request_id: &str) -> Response {
        let audit_id = match self {
            Refusal::OutcomeUnknown(audit_id) => audit_id,
            _ => None,
        };
        let body = ErrorResponse {
            error: ErrorDetail {
                audit_id,
                code: self.code().to_string(),
                fields: None,
                message: self.message().to_string(),
                request_id: request_id.to_string(),
            },
        };
        mark_rendered((self.status(), Json(body)).into_response())
    }
}

pub fn fingerprint(method: &str, path_and_query: &str, body: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(method.as_bytes());
    hasher.update(b"\n");
    hasher.update(path_and_query.as_bytes());
    hasher.update(b"\n");
    hasher.update(body);
    hasher.finalize().into()
}

pub fn is_valid_key(key: &[u8]) -> bool {
    (1..=MAX_KEY_LEN).contains(&key.len()) && key.iter().all(u8::is_ascii_graphic)
}

pub fn stored_body(body: &[u8]) -> Option<&[u8]> {
    (body.len() <= MAX_STORED_BODY).then_some(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bodies_up_to_one_mebibyte_are_stored() {
        assert_eq!(MAX_STORED_BODY, 1_048_576);
        let body = vec![b'x'; MAX_STORED_BODY + 1];
        let fits = stored_body(&body[..MAX_STORED_BODY]).map(<[u8]>::len);
        assert_eq!(fits, Some(MAX_STORED_BODY));
        assert_eq!(stored_body(&body), None);
    }
}
