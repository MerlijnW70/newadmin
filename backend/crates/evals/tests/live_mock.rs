#![cfg(test)]

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ai::{ClaudeProvider, MessagesResponse};
use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use axum::routing::post;
use config::{AiSettings, SecretKey};
use evals::{Case, Plan, Source, Verdict, cases_dir, load_cases, run_cases};
use serde_json::{Value, json};

const KEY: &str = "test-key-not-real";
const MODEL: &str = "claude-eval-chat-test";
const SMALL: &str = "claude-eval-small-test";
const LARGE: &str = "claude-eval-large-test";

#[derive(Default)]
struct MockState {
    queue: Mutex<VecDeque<String>>,
    requests: Mutex<Vec<(HeaderMap, Value)>>,
}

struct Mock {
    base_url: String,
    state: Arc<MockState>,
}

async fn serve(
    State(state): State<Arc<MockState>>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    state.requests.lock().unwrap().push((headers, body));
    let next = state.queue.lock().unwrap().pop_front();
    let text = next.unwrap_or_else(|| json!({ "type": "error" }).to_string());
    ([("content-type", "application/json")], text)
}

fn anthropic(response: &MessagesResponse, model: &str, n: usize) -> String {
    json!({
        "id": format!("msg_fictional_{n}"),
        "type": "message",
        "role": "assistant",
        "model": model,
        "content": response.content,
        "stop_reason": response.stop_reason,
        "stop_sequence": null,
        "usage": response.usage,
    })
    .to_string()
}

impl Mock {
    async fn start(case: &Case, models: &[&str]) -> Mock {
        let state = Arc::new(MockState::default());
        for (n, response) in case.recorded.iter().enumerate() {
            let body = anthropic(response, models[n.min(models.len() - 1)], n);
            state.queue.lock().unwrap().push_back(body);
        }
        let app = Router::new()
            .route("/v1/messages", post(serve))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Mock {
            base_url: format!("http://{address}"),
            state,
        }
    }

    fn requests(&self) -> Vec<(HeaderMap, Value)> {
        self.state.requests.lock().unwrap().clone()
    }
}

fn settings(base_url: &str) -> AiSettings {
    AiSettings {
        api_key: Some(SecretKey::new(KEY)),
        base_url: base_url.to_string(),
        model: MODEL.into(),
        extract_model_small: SMALL.into(),
        extract_model_large: LARGE.into(),
        ..AiSettings::default()
    }
}

fn case(id: &str) -> Case {
    let cases = load_cases(&cases_dir()).unwrap();
    cases.into_iter().find(|case| case.id == id).unwrap()
}

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("evals-record-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn bytes(path: PathBuf) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

#[tokio::test]
async fn r7_a_live_chat_run_reaches_the_mock_and_records_into_a_temporary_directory() {
    let case = case("chat-nl-create-client");
    let original = bytes(cases_dir().join(&case.file));
    let mock = Mock::start(&case, &[MODEL]).await;
    let settings = settings(&mock.base_url);
    let provider = ClaudeProvider::new(&settings).unwrap().unwrap();
    let dir = temp_dir();
    let plan = Plan {
        cases_dir: cases_dir(),
        settings,
        source: Source::Live(&provider),
        record: Some(dir.clone()),
    };
    let report = run_cases(&plan, std::slice::from_ref(&case)).await.unwrap();
    assert_eq!(report.failed(), 0, "{}", report.text());
    assert_eq!(report.model, MODEL);
    assert_eq!(report.models.get(MODEL), Some(&3));
    assert_eq!(report.cases[0].result, Verdict::Pass);
    let requests = mock.requests();
    assert_eq!(requests.len(), 3);
    for (headers, body) in &requests {
        assert_eq!(headers["x-api-key"], KEY);
        assert_eq!(body["model"], MODEL);
    }
    let first = &requests[0].1["messages"][0]["content"][0]["text"];
    assert_eq!(first, &json!(case.input));
    let answered = &requests[1].1["messages"][2]["content"][0];
    assert_eq!(answered["type"], "tool_result");
    assert_eq!(answered["is_error"], false);
    let written = dir.join(&case.file);
    let recorded = std::fs::read_to_string(&written).unwrap();
    let parsed: Case = serde_json::from_str(&recorded).unwrap();
    assert_eq!(parsed.recorded, case.recorded);
    assert_eq!(
        (parsed.id.as_str(), &parsed.expected),
        (case.id.as_str(), &case.expected)
    );
    assert!(recorded.ends_with("}\n"));
    assert_eq!(bytes(cases_dir().join(&case.file)), original);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn r7_a_live_extraction_sends_the_fixture_with_the_configured_models() {
    let case = case("extraction-nl-iban-fails-mod97");
    let mock = Mock::start(&case, &[SMALL, LARGE]).await;
    let settings = settings(&mock.base_url);
    let provider = ClaudeProvider::new(&settings).unwrap().unwrap();
    let plan = Plan {
        cases_dir: cases_dir(),
        settings,
        source: Source::Live(&provider),
        record: None,
    };
    let report = run_cases(&plan, std::slice::from_ref(&case)).await.unwrap();
    assert_eq!(report.failed(), 0, "{}", report.text());
    assert_eq!(report.cases[0].models, [SMALL, LARGE]);
    assert!(report.cases[0].escalated);
    assert_eq!(report.kinds[0].escalation_rate, Some(1.0));
    let requests = mock.requests();
    let models: Vec<&Value> = requests.iter().map(|(_, body)| &body["model"]).collect();
    assert_eq!(models, [SMALL, LARGE]);
    let source = &requests[0].1["messages"][0]["content"][0]["source"];
    assert_eq!(source["media_type"], "application/pdf");
    let fixture = bytes(
        cases_dir()
            .join("fixtures")
            .join(case.input.text().unwrap()),
    );
    use base64::Engine;
    let encoded = base64::engine::general_purpose::STANDARD.encode(fixture);
    assert_eq!(source["data"], json!(encoded));
}

#[tokio::test]
async fn r7_a_case_without_responses_is_not_written_back() {
    let mut case = case("chat-en-create-client");
    case.setup.steps.push(evals::case::SetupStep {
        key: None,
        tool: "clients.nope".into(),
        input: json!({}),
    });
    let mock = Mock::start(&case, &[MODEL]).await;
    let settings = settings(&mock.base_url);
    let provider = ClaudeProvider::new(&settings).unwrap().unwrap();
    let dir = temp_dir();
    let plan = Plan {
        cases_dir: cases_dir(),
        settings,
        source: Source::Live(&provider),
        record: Some(dir.clone()),
    };
    let report = run_cases(&plan, std::slice::from_ref(&case)).await.unwrap();
    assert_eq!(report.failed(), 1);
    assert!(mock.requests().is_empty());
    assert!(!dir.join(&case.file).exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn r7_a_live_failure_is_reported_and_its_partial_recording_is_written() {
    let mut case = case("chat-en-create-client");
    case.recorded.truncate(1);
    let mock = Mock::start(&case, &[MODEL]).await;
    let settings = settings(&mock.base_url);
    let provider = ClaudeProvider::new(&settings).unwrap().unwrap();
    let dir = temp_dir();
    let plan = Plan {
        cases_dir: cases_dir(),
        settings,
        source: Source::Live(&provider),
        record: Some(dir.clone()),
    };
    let report = run_cases(&plan, std::slice::from_ref(&case)).await.unwrap();
    assert_eq!(report.failed(), 1);
    assert_eq!(mock.requests().len(), 2);
    let error = report.cases[0].error.clone().unwrap();
    assert!(
        error.starts_with("internal error: unreadable AI response"),
        "{error}"
    );
    let parsed: Case =
        serde_json::from_str(&std::fs::read_to_string(dir.join(&case.file)).unwrap()).unwrap();
    assert_eq!(parsed.recorded, case.recorded);
    std::fs::remove_dir_all(dir).unwrap();
}
