#![cfg(test)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use ai::provider::Completion;
use ai::{MessagesRequest, MessagesResponse, Mode, Provider, Usage};
use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use config::{AiSettings, AppIdentity, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const CHAT: &str = "/api/v1/ai/chat";
const STATUS: &str = "/api/v1/ai/status";
const DEMO_NL: &str =
    "De AI draait in demomodus: er is geen API-sleutel ingesteld. Er is niets gewijzigd.";

struct Scripted {
    queue: Mutex<VecDeque<MessagesResponse>>,
    requests: Mutex<Vec<MessagesRequest>>,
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
        let next = self.queue.lock().unwrap().pop_front().unwrap();
        Box::pin(async move { Ok(next) })
    }
}

fn response(content: Vec<Value>, stop_reason: &str) -> MessagesResponse {
    MessagesResponse {
        content,
        stop_reason: stop_reason.into(),
        usage: Usage::default(),
    }
}

fn tool_use(id: &str, name: &str, input: Value) -> MessagesResponse {
    let block = json!({ "type": "tool_use", "id": id, "name": name, "input": input });
    response(vec![block], "tool_use")
}

fn state(db: &Db) -> AppState {
    let settings = Settings::from_lookup(&|_| None).unwrap();
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    AppState::new(identity, settings, Some(db.clone()))
}

struct Session {
    app: Router,
    cookie: String,
    csrf: String,
}

impl Session {
    async fn register(app: &Router) -> Session {
        let body = json!({
            "email": "ann@example.test",
            "password": "correct horse battery",
            "display_name": "Ann",
            "organization_name": "Fictional Works",
        });
        let signed_out = Session::signed_out(app);
        let (status, cookies, _) = signed_out.go("POST", "/api/v1/auth/register", body).await;
        assert!(status < 300, "{status}");
        let cookie = |name: &str| {
            let prefix = format!("{name}=");
            let found = cookies.iter().find(|c| c.starts_with(&prefix)).unwrap();
            found
                .get(prefix.len()..)
                .unwrap()
                .split(';')
                .next()
                .unwrap()
                .to_string()
        };
        Session {
            app: app.clone(),
            cookie: format!("session={}", cookie("session")),
            csrf: cookie("csrf"),
        }
    }

    fn signed_out(app: &Router) -> Session {
        Session {
            app: app.clone(),
            cookie: String::new(),
            csrf: String::new(),
        }
    }

    async fn go(&self, method: &str, uri: &str, body: Value) -> (u16, Vec<String>, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        if !self.cookie.is_empty() {
            builder = builder.header(header::COOKIE, &self.cookie);
            builder = builder.header("x-csrf-token", &self.csrf);
        }
        let request = if body.is_null() {
            builder.body(Body::empty()).unwrap()
        } else {
            let builder = builder.header(header::CONTENT_TYPE, "application/json");
            builder.body(Body::from(body.to_string())).unwrap()
        };
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let cookies = response.headers().get_all(header::SET_COOKIE).iter();
        let cookies = cookies.map(|v| v.to_str().unwrap().to_string()).collect();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, cookies, body)
    }
}

#[tokio::test]
async fn e8_demo_chat_and_status() {
    let test_db = TestDb::create().await.unwrap();
    let app = build_router(state(test_db.db()));
    let owner = Session::register(&app).await;
    let (status, _, body) = owner.go("GET", STATUS, Value::Null).await;
    assert_eq!(status, 200);
    assert_eq!(body, json!({ "mode": "demo", "model": "demo" }));
    let (status, _, body) = owner.go("POST", CHAT, json!({ "message": "Hi" })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        (body["mode"].as_str(), body["model"].as_str()),
        (Some("demo"), Some("demo"))
    );
    assert_eq!(body["reply"], DEMO_NL);
    assert_eq!(body["proposal"], Value::Null);
    assert_eq!(body["proposal_error"], Value::Null);
    assert_eq!(
        (body["rounds"].as_u64(), body["limit_reached"].as_bool()),
        (Some(1), Some(false))
    );
    assert_eq!(body["usage"]["input_tokens"], 0);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e8_chat_rejects_signed_out_and_empty_messages() {
    let test_db = TestDb::create().await.unwrap();
    let app = build_router(state(test_db.db()));
    let signed_out = Session::signed_out(&app);
    let (status, _, _) = signed_out.go("GET", STATUS, Value::Null).await;
    assert_eq!(status, 401);
    let (status, _, _) = signed_out
        .go("POST", CHAT, json!({ "message": "Hi" }))
        .await;
    assert_eq!(status, 401);
    let owner = Session::register(&app).await;
    let (status, _, body) = owner.go("POST", CHAT, json!({ "message": "  " })).await;
    assert_eq!(status, 422, "{body}");
    assert_eq!(body["error"]["fields"][0]["field"], "message");
    assert_eq!(body["error"]["fields"][0]["code"], "invalid_length");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e8_a_scripted_turn_returns_a_pending_proposal() {
    let test_db = TestDb::create().await.unwrap();
    let client = json!({ "input": { "kind": "company", "name": "Fictional Bakery BV" } });
    let reference = json!({ "$step": 0, "$pointer": "/id" });
    let document = json!({ "kind": "invoice", "header": { "client_id": reference } });
    let reply = json!({ "type": "text", "text": "I prepared a client and an invoice." });
    let script = [
        tool_use("tu_1", "clients_create", client.clone()),
        tool_use("tu_2", "documents_create", document.clone()),
        response(vec![reply], "end_turn"),
    ];
    let provider = Arc::new(Scripted {
        queue: Mutex::new(script.into()),
        requests: Mutex::new(Vec::new()),
    });
    let settings = AiSettings {
        max_tokens: 2048,
        ..AiSettings::default()
    };
    let state = state(test_db.db())
        .with_ai(provider.clone())
        .with_ai_settings(settings);
    let app = build_router(state);
    let owner = Session::register(&app).await;
    let (status, _, body) = owner.go("GET", STATUS, Value::Null).await;
    assert_eq!(
        (status, body),
        (200, json!({ "mode": "live", "model": "scripted-model" }))
    );
    let message = json!({ "message": "Invoice the bakery", "document_id": null });
    let (status, _, body) = owner.go("POST", CHAT, message).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["mode"], "live");
    assert_eq!(body["rounds"], 3);
    assert_eq!(provider.requests.lock().unwrap()[0].max_tokens, 2048);
    let proposal = &body["proposal"];
    assert_eq!(proposal["status"], "pending");
    assert_eq!(proposal["summary"], "I prepared a client and an invoice.");
    assert_eq!(proposal["steps"][0]["tool"], "clients.create");
    assert_eq!(proposal["steps"][1]["input"], document);
    let path = format!("/api/v1/ai/proposals/{}", proposal["id"].as_str().unwrap());
    let (status, _, stored) = owner.go("GET", &path, Value::Null).await;
    assert_eq!(status, 200);
    assert_eq!(stored["status"], "pending");
    assert_eq!(&stored, proposal);
    test_db.drop_db().await.unwrap();
}
