use std::collections::VecDeque;
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ai::provider::Completion;
use ai::{MessagesRequest, MessagesResponse, Mode, Provider, Usage};
use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use kernel::AppResult;
use serde_json::{Value, json};

pub mod agent;

pub const KEY: &str = "test-key-not-real";

pub struct Recorded {
    pub headers: HeaderMap,
    pub body: Value,
}

pub struct MockState {
    pub status: AtomicU16,
    pub delay_ms: AtomicU64,
    pub body: Mutex<String>,
    pub requests: Mutex<Vec<Recorded>>,
}

pub struct Mock {
    pub base_url: String,
    pub state: Arc<MockState>,
}

pub fn success() -> Value {
    json!({
        "id": "msg_fictional",
        "type": "message",
        "role": "assistant",
        "content": [
            { "type": "thinking", "thinking": "Count the clients.", "signature": "sig-fictional" },
            { "type": "text", "text": "There is one client." },
        ],
        "stop_reason": "end_turn",
        "usage": {
            "input_tokens": 120,
            "output_tokens": 30,
            "cache_read_input_tokens": 7,
            "cache_creation_input_tokens": 5,
        },
    })
}

impl Mock {
    pub async fn start() -> Mock {
        let state = Arc::new(MockState {
            status: AtomicU16::new(200),
            delay_ms: AtomicU64::new(0),
            body: Mutex::new(success().to_string()),
            requests: Mutex::new(Vec::new()),
        });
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

    pub fn respond(&self, status: u16, body: &str) {
        self.state.status.store(status, Ordering::SeqCst);
        *self.state.body.lock().unwrap() = body.to_string();
    }

    pub fn delay(&self, millis: u64) {
        self.state.delay_ms.store(millis, Ordering::SeqCst);
    }

    pub fn requests(&self) -> Vec<(HeaderMap, Value)> {
        let requests = self.state.requests.lock().unwrap();
        requests
            .iter()
            .map(|r| (r.headers.clone(), r.body.clone()))
            .collect()
    }
}

async fn serve(State(state): State<Arc<MockState>>, headers: HeaderMap, body: Bytes) -> Response {
    let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    state
        .requests
        .lock()
        .unwrap()
        .push(Recorded { headers, body });
    let delay = state.delay_ms.load(Ordering::SeqCst);
    if delay > 0 {
        tokio::time::sleep(Duration::from_millis(delay)).await;
    }
    let status = StatusCode::from_u16(state.status.load(Ordering::SeqCst)).unwrap();
    let text = state.body.lock().unwrap().clone();
    (status, [("content-type", "application/json")], text).into_response()
}

pub struct Scripted {
    queue: Mutex<VecDeque<AppResult<MessagesResponse>>>,
    pub fallback: Option<MessagesResponse>,
    requests: Mutex<Vec<MessagesRequest>>,
}

impl Scripted {
    pub fn new(script: Vec<AppResult<MessagesResponse>>) -> Scripted {
        Scripted {
            queue: Mutex::new(script.into()),
            fallback: None,
            requests: Mutex::new(Vec::new()),
        }
    }

    pub fn requests(&self) -> Vec<MessagesRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl Provider for Scripted {
    fn mode(&self) -> Mode {
        Mode::Live
    }

    fn model(&self) -> &str {
        "scripted-model"
    }

    fn complete<'a>(&'a self, request: &'a MessagesRequest) -> Completion<'a> {
        self.requests.lock().unwrap().push(request.clone());
        let next = self.queue.lock().unwrap().pop_front();
        let next = next.unwrap_or_else(|| Ok(self.fallback.clone().unwrap()));
        Box::pin(async move { next })
    }
}

pub fn usage(n: u64) -> Usage {
    let [input_tokens, output_tokens] = [10 * n, 5 * n];
    let [cache_read_input_tokens, cache_creation_input_tokens] = [n, 2 * n];
    Usage {
        input_tokens,
        output_tokens,
        cache_read_input_tokens,
        cache_creation_input_tokens,
    }
}

pub fn tool_use(id: &str, name: &str, input: Value) -> AppResult<MessagesResponse> {
    Ok(MessagesResponse {
        content: vec![
            json!({ "type": "thinking", "thinking": "Plan.", "signature": format!("sig-{id}") }),
            json!({ "type": "text", "text": "Looking." }),
            json!({ "type": "tool_use", "id": id, "name": name, "input": input }),
        ],
        stop_reason: "tool_use".into(),
        usage: usage(1),
    })
}

pub fn end(texts: &[&str]) -> AppResult<MessagesResponse> {
    let content = texts
        .iter()
        .map(|text| json!({ "type": "text", "text": text }))
        .collect();
    Ok(MessagesResponse {
        content,
        stop_reason: "end_turn".into(),
        usage: usage(1),
    })
}
