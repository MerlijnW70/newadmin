#![cfg(test)]

pub mod support;

use std::time::Duration;

use ai::{ClaudeProvider, Message, MessagesRequest, Mode, Provider, ToolDef, Usage};
use config::{AiSettings, SecretKey};
use kernel::AppError;
use serde_json::{Value, json};
use support::{KEY, Mock, success};

fn settings(base_url: &str) -> AiSettings {
    AiSettings {
        api_key: Some(SecretKey::new(KEY)),
        base_url: base_url.to_string(),
        model: "claude-opus-5-5".into(),
        max_tokens: 2048,
        timeout: Duration::from_secs(5),
        ..AiSettings::default()
    }
}

fn provider(base_url: &str) -> ClaudeProvider {
    ClaudeProvider::new(&settings(base_url)).unwrap().unwrap()
}

fn request() -> MessagesRequest {
    MessagesRequest {
        model: "claude-opus-5-5".into(),
        max_tokens: 2048,
        system: "You help run the books.".into(),
        messages: vec![
            Message {
                role: "user".into(),
                content: vec![json!({ "type": "text", "text": "How many clients?" })],
            },
            Message {
                role: "assistant".into(),
                content: vec![json!({ "type": "thinking", "thinking": "t", "signature": "s1" })],
            },
        ],
        tools: vec![ToolDef {
            name: "clients_list".into(),
            description: "List the clients.".into(),
            input_schema: json!({ "type": "object" }),
        }],
    }
}

async fn failure(status: u16, body: &str) -> AppError {
    let mock = Mock::start().await;
    mock.respond(status, body);
    let error = provider(&mock.base_url).complete(&request()).await;
    let error = error.unwrap_err();
    assert!(!format!("{error:?}").contains(KEY));
    assert!(!error.to_string().contains(KEY));
    error
}

#[tokio::test]
async fn r3_sends_the_exact_headers_and_no_thinking_field() {
    let mock = Mock::start().await;
    provider(&format!("{}/", mock.base_url))
        .complete(&request())
        .await
        .unwrap();
    let requests = mock.requests();
    assert_eq!(requests.len(), 1);
    let (headers, body) = &requests[0];
    assert_eq!(headers["x-api-key"], KEY);
    assert_eq!(headers["anthropic-version"], "2026-10-21");
    assert_eq!(headers["content-type"], "application/json");
    assert!(body.get("thinking").is_none(), "{body}");
}

#[tokio::test]
async fn r3_body_has_exactly_the_request_fields() {
    let mock = Mock::start().await;
    provider(&mock.base_url).complete(&request()).await.unwrap();
    let (_, body) = &mock.requests()[0];
    let mut keys: Vec<&String> = body.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(keys, ["max_tokens", "messages", "model", "system", "tools"]);
    assert_eq!(body, &serde_json::to_value(request()).unwrap());
    assert_eq!(body["messages"][1]["content"][0]["signature"], "s1");
    assert_eq!(
        body["tools"][0]["input_schema"],
        json!({ "type": "object" })
    );
}

#[tokio::test]
async fn r3_a_200_is_parsed_with_raw_content_blocks() {
    let mock = Mock::start().await;
    let client = provider(&mock.base_url);
    assert_eq!(client.mode(), Mode::Live);
    assert_eq!(client.model(), "claude-opus-5-5");
    let response = client.complete(&request()).await.unwrap();
    assert_eq!(
        response.content,
        success()["content"].as_array().unwrap().clone()
    );
    assert_eq!(response.stop_reason, "end_turn");
    let usage = Usage {
        input_tokens: 120,
        output_tokens: 30,
        cache_read_input_tokens: 7,
        cache_creation_input_tokens: 5,
    };
    assert_eq!(response.usage, usage);
}

#[tokio::test]
async fn r3_missing_usage_fields_default_to_zero() {
    let mock = Mock::start().await;
    let body = json!({ "content": [], "stop_reason": "end_turn", "usage": { "input_tokens": 3 } });
    mock.respond(200, &body.to_string());
    let response = provider(&mock.base_url).complete(&request()).await;
    let usage = response.unwrap().usage;
    assert_eq!((usage.input_tokens, usage.output_tokens), (3, 0));
    assert_eq!(
        usage.cache_read_input_tokens + usage.cache_creation_input_tokens,
        0
    );
}

#[tokio::test]
async fn r3_auth_failures_are_conflicts() {
    for status in [401, 403] {
        let error = failure(status, "{}").await;
        assert_eq!(error.code(), "ai_auth_failed");
        assert_eq!(error.status_code(), 409);
    }
}

#[tokio::test]
async fn r3_429_is_rate_limited() {
    assert_eq!(failure(429, "{}").await, AppError::RateLimited);
}

#[tokio::test]
async fn r3_server_errors_and_529_are_unavailable() {
    for status in [500, 503, 529, 599] {
        assert_eq!(
            failure(status, "{}").await,
            AppError::Unavailable,
            "{status}"
        );
    }
}

#[tokio::test]
async fn r3_client_errors_are_internal_with_the_api_error() {
    for status in [400, 404, 413, 422] {
        let body = json!({
            "type": "error",
            "error": { "type": "invalid_request_error", "message": "max_tokens is too large" },
        });
        let error = failure(status, &body.to_string()).await;
        let expected = format!(
            "AI provider returned {status}: invalid_request_error: max_tokens is too large"
        );
        assert_eq!(error, AppError::Internal(expected));
    }
    let error = failure(400, "not json").await;
    assert_eq!(
        error,
        AppError::Internal("AI provider returned 400: unknown: ".into())
    );
}

#[tokio::test]
async fn r3_an_unparseable_200_is_internal() {
    let error = failure(200, "{\"content\": 5}").await;
    let AppError::Internal(message) = &error else {
        panic!("expected AppError::Internal(..), got {error:?}");
    };
    assert!(message.starts_with("unreadable AI response: "), "{message}");
}

#[tokio::test]
async fn r3_a_slow_response_times_out() {
    let mock = Mock::start().await;
    mock.delay(3000);
    let mut slow = settings(&mock.base_url);
    slow.timeout = Duration::from_millis(300);
    let client = ClaudeProvider::new(&slow).unwrap().unwrap();
    let error = client.complete(&request()).await.unwrap_err();
    assert_eq!(error, AppError::Timeout);
}

#[tokio::test]
async fn r3_a_connection_error_is_unavailable() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let client = provider(&format!("http://{address}"));
    let error = client.complete(&request()).await.unwrap_err();
    assert_eq!(error, AppError::Unavailable);
}

#[tokio::test]
async fn r3_no_key_means_no_client() {
    let mut keyless = settings("http://127.0.0.1:9");
    keyless.api_key = None;
    assert!(ClaudeProvider::new(&keyless).unwrap().is_none());
}

#[tokio::test]
async fn r3_the_key_never_appears_in_debug_output() {
    let mock = Mock::start().await;
    let settings = settings(&mock.base_url);
    let client = ClaudeProvider::new(&settings).unwrap().unwrap();
    for text in [format!("{settings:?}"), format!("{client:?}")] {
        assert!(!text.contains(KEY), "{text}");
        assert!(text.contains("***"), "{text}");
    }
    let body: Value = json!({ "error": { "type": "authentication_error", "message": "bad key" } });
    let error = failure(401, &body.to_string()).await;
    assert!(!format!("{error:?}").contains(KEY));
}
