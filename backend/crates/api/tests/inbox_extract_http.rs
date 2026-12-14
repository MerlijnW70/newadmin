#![cfg(test)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ai::ClaudeProvider;
use api::{AppState, build_router};
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, Request, header};
use axum::routing::post;
use config::{AiSettings, AppIdentity, SecretKey, Settings};
use db::TestDb;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";
const UPLOAD: &str = "/api/v1/inbox/upload";
const INBOX: &str = "/api/v1/inbox";
const PROPOSALS: &str = "/api/v1/ai/proposals";
const PDF: &[u8] = include_bytes!("../../inbox/tests/fixtures/tiny.pdf");
const SMALL: &str = "claude-small-test";
const LARGE: &str = "claude-large-test";
const WAIT: Duration = Duration::from_secs(60);

#[derive(Default)]
struct MockState {
    replies: Mutex<VecDeque<String>>,
    requests: Mutex<Vec<Value>>,
}

async fn serve(State(state): State<Arc<MockState>>, body: Bytes) -> (HeaderMap, String) {
    let request = serde_json::from_slice(&body).unwrap_or(Value::Null);
    state.requests.lock().unwrap().push(request);
    let reply = state
        .replies
        .lock()
        .unwrap()
        .pop_front()
        .unwrap_or_default();
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
    (headers, reply)
}

async fn mock() -> (String, Arc<MockState>) {
    let state = Arc::new(MockState::default());
    let app = Router::new()
        .route("/v1/messages", post(serve))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{address}"), state)
}

fn fields() -> Value {
    json!({
        "kind": "invoice",
        "number": "SUP-2026-0401",
        "issue_date": "2026-06-01",
        "currency": "EUR",
        "supplier_name": "Fictional Paper BV",
        "payee_iban": "BE68539007547034",
        "lines": [
            { "description": "Fictional paper", "quantity": "4", "line_extension_cents": 8000 },
        ],
        "line_extension_cents": 8000,
        "tax_exclusive_cents": 8000,
        "tax_cents": 1680,
        "tax_inclusive_cents": 9680,
        "payable_cents": 9680,
    })
}

fn tool_reply(input: Value) -> String {
    json!({
        "id": "msg_fictional",
        "type": "message",
        "role": "assistant",
        "content": [{ "type": "tool_use", "id": "toolu_1", "name": "record_fields", "input": input }],
        "stop_reason": "tool_use",
        "usage": { "input_tokens": 900, "output_tokens": 120 },
    })
    .to_string()
}

fn text_reply() -> String {
    json!({
        "id": "msg_fictional",
        "type": "message",
        "role": "assistant",
        "content": [{ "type": "text", "text": "Unreadable." }],
        "stop_reason": "end_turn",
        "usage": { "input_tokens": 800, "output_tokens": 10 },
    })
    .to_string()
}

struct Reply {
    status: u16,
    headers: HeaderMap,
    body: Value,
}

impl Reply {
    fn cookie(&self, name: &str) -> String {
        let prefix = format!("{name}=");
        let cookies = self.headers.get_all(header::SET_COOKIE).iter();
        let mut values = cookies.map(|value| value.to_str().unwrap());
        let found = values.find(|cookie| cookie.starts_with(&prefix)).unwrap();
        found
            .get(prefix.len()..)
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    }

    fn is(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.body);
        &self.body
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.body);
        assert_eq!(self.body["error"]["code"], code, "{}", self.body);
    }
}

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: Vec<u8>,
) -> Reply {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let request = builder.body(Body::from(body)).unwrap();
    let response = tokio::time::timeout(WAIT, app.clone().oneshot(request)).await;
    let response = response.unwrap().unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Reply {
        status,
        headers,
        body,
    }
}

struct User {
    app: Router,
    cookie: String,
    csrf: String,
}

impl User {
    fn from_reply(app: &Router, reply: &Reply) -> User {
        assert!(reply.status < 300, "{}", reply.body);
        User {
            app: app.clone(),
            cookie: format!("session={}", reply.cookie("session")),
            csrf: reply.cookie("csrf"),
        }
    }

    async fn json_with(
        &self,
        method: &str,
        uri: &str,
        extra: &[(&str, &str)],
        body: Value,
    ) -> Reply {
        let mut headers = vec![
            ("cookie", self.cookie.as_str()),
            ("x-csrf-token", self.csrf.as_str()),
            ("content-type", "application/json"),
        ];
        headers.extend_from_slice(extra);
        let bytes = if body.is_null() {
            Vec::new()
        } else {
            body.to_string().into_bytes()
        };
        send(&self.app, method, uri, &headers, bytes).await
    }

    async fn json(&self, method: &str, uri: &str, body: Value) -> Reply {
        self.json_with(method, uri, &[], body).await
    }

    async fn upload(&self, name: &str, bytes: &[u8]) -> String {
        let headers = [
            ("cookie", self.cookie.as_str()),
            ("x-csrf-token", self.csrf.as_str()),
            ("x-file-name", name),
        ];
        let reply = send(&self.app, "POST", UPLOAD, &headers, bytes.to_vec()).await;
        reply.is(201)["id"].as_str().unwrap().to_string()
    }

    async fn extract(&self, id: &str, key: &str) -> Reply {
        let uri = format!("{INBOX}/{id}/extract");
        self.json_with("POST", &uri, &[("idempotency-key", key)], Value::Null)
            .await
    }

    async fn decide(&self, proposal: &Value, action: &str) -> Reply {
        let id = proposal["id"].as_str().unwrap();
        let uri = format!("{PROPOSALS}/{id}/{action}");
        let body = json!({ "expected_version": proposal["version"] });
        self.json("POST", &uri, body).await
    }

    async fn document(&self, id: &str) -> Value {
        let reply = self
            .json("GET", &format!("{INBOX}/{id}"), Value::Null)
            .await;
        reply.is(200).clone()
    }

    async fn join(&self, role: &str, org: &Value) -> User {
        let email = format!("{role}@example.com");
        let invite = json!({ "email": email, "role": role });
        let invited = self
            .json("POST", "/api/v1/members/invitations", invite)
            .await;
        let token = invited.is(201)["token"].clone();
        let user = register(&self.app, &email, &email).await.0;
        let accept = json!({ "token": token });
        user.json("POST", "/api/v1/invitations/accept", accept)
            .await
            .is(200);
        let switch = json!({ "organization_id": org });
        let reply = user
            .json("POST", "/api/v1/auth/switch-organization", switch)
            .await;
        User::from_reply(&self.app, &reply)
    }
}

async fn register(app: &Router, email: &str, organization: &str) -> (User, Value) {
    let body = json!({
        "email": email,
        "password": PASSWORD,
        "display_name": email,
        "organization_name": organization,
    });
    let headers = [("content-type", "application/json")];
    let body = body.to_string().into_bytes();
    let reply = send(app, "POST", "/api/v1/auth/register", &headers, body).await;
    let org = reply.body["active_organization_id"].clone();
    (User::from_reply(app, &reply), org)
}

async fn world() -> (TestDb, Router, Arc<MockState>) {
    let test_db = TestDb::create().await.unwrap();
    let (base_url, mock) = mock().await;
    let ai_settings = AiSettings {
        api_key: Some(SecretKey::new("test-key-not-real")),
        base_url,
        extract_model_small: SMALL.into(),
        extract_model_large: LARGE.into(),
        max_tokens: 2048,
        timeout: Duration::from_secs(10),
        ..AiSettings::default()
    };
    let provider = ClaudeProvider::new(&ai_settings).unwrap().unwrap();
    let settings = Settings::from_lookup(&|_| None).unwrap();
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    let state = AppState::new(identity, settings, Some(test_db.db().clone()))
        .with_ai(Arc::new(provider))
        .with_ai_settings(ai_settings);
    (test_db, build_router(state), mock)
}

fn script(mock: &MockState, replies: &[String]) {
    mock.replies.lock().unwrap().extend(replies.iter().cloned());
}

fn models(mock: &MockState) -> Vec<Value> {
    let requests = mock.requests.lock().unwrap();
    requests
        .iter()
        .map(|request| request["model"].clone())
        .collect()
}

#[tokio::test]
async fn r6_r2_an_extracted_proposal_once_approved_records_ai_fields() {
    let (test_db, app, mock) = world().await;
    let (ann, _) = register(&app, "owner@example.com", "Fictional Buyer").await;
    let id = ann.upload("scan.pdf", PDF).await;
    script(&mock, &[text_reply(), tool_reply(fields())]);
    let created = ann.extract(&id, "extract-1").await;
    let proposal = created.is(201).clone();
    assert_eq!(models(&mock), [json!(SMALL), json!(LARGE)]);
    assert_eq!(proposal["origin"], "extraction");
    assert_eq!(proposal["model"], LARGE);
    assert_eq!(proposal["status"], "pending");
    assert_eq!(
        proposal["summary"],
        "Fields for SUP-2026-0401 from Fictional Paper BV"
    );
    assert_eq!(proposal["rationale"], "All checks passed");
    assert_eq!(proposal["steps"][0]["tool"], "inbox.record_fields");
    assert_eq!(proposal["steps"][0]["input"]["inbox_id"], id);
    let replay = ann.extract(&id, "extract-1").await;
    assert_eq!(replay.is(201), &proposal);
    assert_eq!(replay.headers["idempotent-replayed"], "true");
    assert_eq!(mock.requests.lock().unwrap().len(), 2);
    let listed = ann.json("GET", PROPOSALS, Value::Null).await;
    assert_eq!(listed.is(200)["proposals"][0]["id"], proposal["id"]);
    assert_eq!(ann.document(&id).await["status"], "pending_extraction");
    let applied = ann.decide(&proposal, "apply").await;
    assert_eq!(applied.is(200)["status"], "applied");
    let document = ann.document(&id).await;
    assert_eq!(document["status"], "received");
    assert_eq!(document["fields_source"], "ai");
    assert_eq!(document["number"], "SUP-2026-0401");
    ann.extract(&id, "extract-2")
        .await
        .fails(409, "inbox_fields_not_pending");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_a_rejected_proposal_frees_the_document() {
    let (test_db, app, mock) = world().await;
    let (ann, _) = register(&app, "owner@example.com", "Fictional Buyer").await;
    let id = ann.upload("scan.pdf", PDF).await;
    script(&mock, &[tool_reply(fields()), tool_reply(fields())]);
    let first = ann.extract(&id, "extract-1").await.is(201).clone();
    assert_eq!(first["model"], SMALL);
    ann.extract(&id, "extract-2")
        .await
        .fails(409, "inbox_extraction_open");
    let rejected = ann.decide(&first, "reject").await;
    assert_eq!(rejected.is(200)["status"], "rejected");
    let document = ann.document(&id).await;
    assert_eq!(document["status"], "pending_extraction");
    assert_eq!(document["fields_source"], Value::Null);
    let second = ann.extract(&id, "extract-3").await.is(201).clone();
    assert_ne!(second["id"], first["id"]);
    assert_eq!(models(&mock), [json!(SMALL), json!(SMALL)]);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5_two_unreadable_answers_give_422_and_no_proposal() {
    let (test_db, app, mock) = world().await;
    let (ann, _) = register(&app, "owner@example.com", "Fictional Buyer").await;
    let id = ann.upload("scan.pdf", PDF).await;
    script(&mock, &[text_reply(), text_reply()]);
    let failed = ann.extract(&id, "extract-1").await;
    failed.fails(422, "inbox_extraction_failed");
    let message = "The document could not be read: claude-small-test: no record_fields tool \
                   call; claude-large-test: no record_fields tool call";
    assert_eq!(failed.body["error"]["message"], message);
    let listed = ann.json("GET", PROPOSALS, Value::Null).await;
    assert_eq!(listed.is(200)["proposals"], json!([]));
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r6_read_only_members_and_missing_csrf_are_refused() {
    let (test_db, app, mock) = world().await;
    let (ann, org) = register(&app, "owner@example.com", "Fictional Buyer").await;
    let id = ann.upload("scan.pdf", PDF).await;
    let reader = ann.join("readonly", &org).await;
    reader
        .extract(&id, "reader-1")
        .await
        .fails(403, "permission_denied");
    let uri = format!("{INBOX}/{id}/extract");
    let no_csrf = [("cookie", ann.cookie.as_str())];
    let refused = send(&app, "POST", &uri, &no_csrf, Vec::new()).await;
    refused.fails(403, "csrf_failed");
    let missing = ann
        .extract("00000000-0000-0000-0000-000000000000", "gone-1")
        .await;
    missing.fails(404, "not_found");
    assert!(mock.requests.lock().unwrap().is_empty());
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r6_the_demo_provider_is_refused() {
    let test_db = TestDb::create().await.unwrap();
    let settings = Settings::from_lookup(&|_| None).unwrap();
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    let app = build_router(AppState::new(
        identity,
        settings,
        Some(test_db.db().clone()),
    ));
    let (ann, _) = register(&app, "owner@example.com", "Fictional Buyer").await;
    let id = ann.upload("scan.pdf", PDF).await;
    ann.extract(&id, "demo-1")
        .await
        .fails(409, "ai_extraction_unavailable");
    test_db.drop_db().await.unwrap();
}
