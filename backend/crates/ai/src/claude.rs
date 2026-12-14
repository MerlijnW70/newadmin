use config::{AiSettings, SecretKey};
use kernel::Code;
use kernel::{AppError, AppResult};
use reqwest::header::CONTENT_TYPE;
use serde_json::Value;

use crate::provider::{Completion, MessagesRequest, MessagesResponse, Mode, Provider};

pub const ANTHROPIC_VERSION: &str = "2026-10-21";
pub const AI_AUTH_FAILED: Code = Code::new("ai_auth_failed");

#[derive(Debug, Clone)]
pub struct ClaudeProvider {
    http: reqwest::Client,
    url: String,
    model: String,
    key: SecretKey,
}

pub fn auth_failed() -> AppError {
    AppError::Conflict {
        code: AI_AUTH_FAILED,
        message: "The AI provider rejected the API key".into(),
    }
}

pub fn api_error(status: u16, body: &[u8]) -> AppError {
    let parsed: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let error = parsed.get("error");
    let field = |name: &str| {
        error
            .and_then(|error| error.get(name))
            .and_then(Value::as_str)
    };
    let kind = field("type").unwrap_or("unknown");
    let message = field("message").unwrap_or("");
    AppError::Internal(format!("AI provider returned {status}: {kind}: {message}"))
}

pub fn status_error(status: u16, body: &[u8]) -> AppError {
    match status {
        401 | 403 => auth_failed(),
        429 => AppError::RateLimited,
        500..=599 => AppError::Unavailable,
        _ => api_error(status, body),
    }
}

pub fn transport_error(error: &reqwest::Error) -> AppError {
    if error.is_timeout() {
        AppError::Timeout
    } else {
        AppError::Unavailable
    }
}

pub fn parse_response(body: &[u8]) -> AppResult<MessagesResponse> {
    serde_json::from_slice(body)
        .map_err(|error| AppError::Internal(format!("unreadable AI response: {error}")))
}

impl ClaudeProvider {
    pub fn new(settings: &AiSettings) -> AppResult<Option<ClaudeProvider>> {
        let Some(key) = settings.api_key.clone() else {
            return Ok(None);
        };
        let http = reqwest::Client::builder()
            .timeout(settings.timeout)
            .build()
            .map_err(|_| AppError::Unavailable)?;
        let base = settings.base_url.trim_end_matches('/');
        Ok(Some(ClaudeProvider {
            http,
            url: format!("{base}/v1/messages"),
            model: settings.model.clone(),
            key,
        }))
    }

    async fn send(&self, request: &MessagesRequest) -> AppResult<MessagesResponse> {
        let response = self
            .http
            .post(&self.url)
            .header("x-api-key", self.key.expose())
            .header("anthropic-version", ANTHROPIC_VERSION)
            .header(CONTENT_TYPE, "application/json")
            .json(request)
            .send()
            .await
            .map_err(|error| transport_error(&error))?;
        let status = response.status().as_u16();
        let body = response
            .bytes()
            .await
            .map_err(|error| transport_error(&error))?;
        if status == 200 {
            parse_response(&body)
        } else {
            Err(status_error(status, &body))
        }
    }
}

impl Provider for ClaudeProvider {
    fn mode(&self) -> Mode {
        Mode::Live
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn complete<'a>(&'a self, request: &'a MessagesRequest) -> Completion<'a> {
        Box::pin(self.send(request))
    }
}
