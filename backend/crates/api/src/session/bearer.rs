use agents::{AGENT_TOKEN_INVALID, AgentPrincipal, AgentToken, resolve};
use axum::extract::FromRequestParts;
use axum::http::header::{AUTHORIZATION, WWW_AUTHENTICATE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use kernel::AppError;

use crate::error_response::render_error;
use crate::{AppState, RequestId};

pub const BEARER_CHALLENGE: &str = "Bearer error=\"invalid_token\"";

const INVALID: AppError = AppError::Unauthenticated {
    code: AGENT_TOKEN_INVALID,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentAuth(pub AgentPrincipal);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BearerRejection {
    pub error: AppError,
    pub request_id: String,
}

impl IntoResponse for BearerRejection {
    fn into_response(self) -> Response {
        let mut response = render_error(&self.error, &self.request_id);
        if response.status() == StatusCode::UNAUTHORIZED {
            response
                .headers_mut()
                .insert(WWW_AUTHENTICATE, HeaderValue::from_static(BEARER_CHALLENGE));
        }
        response
    }
}

pub fn bearer_token(headers: &HeaderMap) -> Option<AgentToken> {
    let value = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    AgentToken::parse(token)
}

async fn principal(headers: &HeaderMap, state: &AppState) -> Result<AgentPrincipal, AppError> {
    let token = bearer_token(headers).ok_or(INVALID)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    resolve(db, &token).await
}

impl FromRequestParts<AppState> for AgentAuth {
    type Rejection = BearerRejection;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, BearerRejection> {
        principal(&parts.headers, state)
            .await
            .map(AgentAuth)
            .map_err(|error| BearerRejection {
                error,
                request_id: parts
                    .extensions
                    .get::<RequestId>()
                    .map(|id| id.as_str().to_owned())
                    .unwrap_or_default(),
            })
    }
}

#[cfg(test)]
mod tests {
    use axum::body::to_bytes;
    use config::{AppIdentity, Settings};
    use serde_json::Value;

    use super::*;

    fn headers(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, HeaderValue::from_str(value).unwrap());
        headers
    }

    #[test]
    fn only_a_bearer_agent_token_is_read() {
        let token = AgentToken::generate();
        let text = token.encode();
        for scheme in ["Bearer", "bearer", "BEARER"] {
            let found = bearer_token(&headers(&format!("{scheme} {text}")));
            assert_eq!(found, Some(token.clone()), "{scheme}");
        }
        assert_eq!(bearer_token(&headers(&format!("Basic {text}"))), None);
        assert_eq!(bearer_token(&headers(&format!("Bearer  {text}"))), None);
        assert_eq!(bearer_token(&headers(&format!("Bearer{text}"))), None);
        assert_eq!(bearer_token(&headers(&text)), None);
        assert_eq!(
            bearer_token(&headers(&format!("Bearer {}", &text[4..]))),
            None
        );
        assert_eq!(bearer_token(&headers("Bearer ")), None);
        assert_eq!(bearer_token(&HeaderMap::new()), None);
    }

    #[tokio::test]
    async fn a_missing_token_is_invalid_and_a_missing_database_unavailable() {
        let identity = AppIdentity {
            name: "Test App".into(),
            slug: "test-app".into(),
        };
        let settings = Settings::from_lookup(&|_| None).unwrap();
        let state = AppState::new(identity, settings, None);
        let missing = principal(&HeaderMap::new(), &state).await;
        assert_eq!(missing, Err(INVALID));
        let text = format!("Bearer {}", AgentToken::generate().encode());
        let found = principal(&headers(&text), &state).await;
        assert_eq!(found, Err(AppError::Unavailable));
    }

    #[tokio::test]
    async fn rejections_render_the_error_and_challenge_only_on_401() {
        let rejection = BearerRejection {
            error: INVALID,
            request_id: "req-1".into(),
        };
        let response = rejection.into_response();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            response.headers().get(WWW_AUTHENTICATE).unwrap(),
            "Bearer error=\"invalid_token\""
        );
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["error"]["code"], "agent_token_invalid");
        assert_eq!(body["error"]["request_id"], "req-1");
        let unavailable = BearerRejection {
            error: AppError::Unavailable,
            request_id: String::new(),
        }
        .into_response();
        assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(unavailable.headers().get(WWW_AUTHENTICATE).is_none());
    }
}
