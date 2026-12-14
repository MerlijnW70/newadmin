#![cfg(test)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use ai::provider::Completion;
use ai::{MessagesRequest, MessagesResponse, Mode, Provider, Usage};
use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, header};
use config::{AiSettings, AppIdentity, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

const PDF: &[u8] = include_bytes!("../../inbox/tests/fixtures/tiny.pdf");
const CHAT: &str = "/api/v1/ai/chat";
const DRAFT: &str = "/api/v1/ai/draft-quote";

struct Scripted {
    queue: Mutex<VecDeque<MessagesResponse>>,
    requests: Mutex<Vec<MessagesRequest>>,
}

impl Scripted {
    fn new(script: Vec<MessagesResponse>) -> Arc<Scripted> {
        Arc::new(Scripted {
            queue: Mutex::new(script.into()),
            requests: Mutex::new(Vec::new()),
        })
    }

    fn calls(&self) -> usize {
        self.requests.lock().unwrap().len()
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
        let next = self.queue.lock().unwrap().pop_front().unwrap();
        Box::pin(async move { Ok(next) })
    }
}

fn response(content: Value, stop_reason: &str) -> MessagesResponse {
    MessagesResponse {
        content: vec![content],
        stop_reason: stop_reason.into(),
        usage: Usage {
            input_tokens: 30,
            output_tokens: 10,
            cache_read_input_tokens: 500,
            cache_creation_input_tokens: 500,
        },
    }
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

    fn exhausted(&self) {
        assert_eq!(self.status, 429, "{}", self.body);
        assert_eq!(self.body["error"]["code"], "ai_budget_exhausted");
        assert_eq!(self.body["error"]["message"], "Too many requests");
    }
}

async fn send(app: &Router, request: Request<Body>) -> Reply {
    let response = app.clone().oneshot(request).await.unwrap();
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

struct Owner {
    app: Router,
    cookie: String,
    csrf: String,
    org: Uuid,
    user: Uuid,
}

impl Owner {
    async fn register(app: &Router) -> Owner {
        let body = json!({
            "email": "owner@example.com",
            "password": "correct horse battery",
            "display_name": "Olive Owner",
            "organization_name": "Fictional Works",
        });
        let request = Request::builder()
            .method("POST")
            .uri("/api/v1/auth/register")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let reply = send(app, request).await;
        assert_eq!(reply.status, 201, "{}", reply.body);
        let id = |value: &Value| Uuid::parse_str(value.as_str().unwrap()).unwrap();
        Owner {
            app: app.clone(),
            cookie: format!("session={}", reply.cookie("session")),
            csrf: reply.cookie("csrf"),
            org: id(&reply.body["active_organization_id"]),
            user: id(&reply.body["account"]["user"]["id"]),
        }
    }

    async fn send(&self, uri: &str, extra: &[(&str, &str)], body: Body) -> Reply {
        let mut builder = Request::builder()
            .method("POST")
            .uri(uri)
            .header(header::COOKIE, &self.cookie)
            .header("x-csrf-token", &self.csrf);
        for (name, value) in extra {
            builder = builder.header(*name, *value);
        }
        send(&self.app, builder.body(body).unwrap()).await
    }

    async fn post(&self, uri: &str, body: Value) -> Reply {
        let json = [("content-type", "application/json")];
        self.send(uri, &json, Body::from(body.to_string())).await
    }
}

fn app(db: &Db, provider: Arc<Scripted>, budget: u64) -> Router {
    let settings = Settings::from_lookup(&|_| None).unwrap();
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    let ai_settings = AiSettings {
        max_tokens: 2048,
        daily_token_budget: Some(budget),
        ..AiSettings::default()
    };
    let state = AppState::new(identity, settings, Some(db.clone()))
        .with_ai(provider)
        .with_ai_settings(ai_settings);
    build_router(state)
}

async fn spend(db: &Db, owner: &Owner, tokens: i64, at: &str) {
    let sql = format!(
        "INSERT INTO ai_usage (organization_id, user_id, mode, model, rounds, input_tokens, \
         output_tokens, created_at) VALUES ($1, $2, 'live', 'scripted-model', 1, $3, 0, {at})"
    );
    sqlx::query(&sql)
        .bind(owner.org)
        .bind(owner.user)
        .bind(tokens)
        .execute(db.pool())
        .await
        .unwrap();
}

async fn count(db: &Db, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

const YESTERDAY: &str = "(date_trunc('day', now() AT TIME ZONE 'Europe/Amsterdam') \
                         AT TIME ZONE 'Europe/Amsterdam') - interval '1 second'";

#[tokio::test]
async fn e5_a_used_up_budget_answers_429_before_any_model_call() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let provider = Scripted::new(Vec::new());
    let app = app(db, provider.clone(), 1000);
    let owner = Owner::register(&app).await;
    spend(db, &owner, 900, YESTERDAY).await;
    spend(db, &owner, 1000, "now()").await;
    owner
        .post(CHAT, json!({ "message": "Hi" }))
        .await
        .exhausted();
    let client = json!({ "kind": "company", "name": "Fictional Bakery BV" });
    let created = owner.post("/api/v1/clients", client).await;
    assert_eq!(created.status, 201, "{}", created.body);
    let draft = json!({ "client_id": created.body["id"], "request": "Two loaves" });
    owner.post(DRAFT, draft).await.exhausted();
    let headers = [("x-file-name", "scan.pdf")];
    let uploaded = owner
        .send("/api/v1/inbox/upload", &headers, Body::from(PDF.to_vec()))
        .await;
    assert_eq!(uploaded.status, 201, "{}", uploaded.body);
    let id = uploaded.body["id"].as_str().unwrap();
    let uri = format!("/api/v1/inbox/{id}/extract");
    owner.send(&uri, &[], Body::empty()).await.exhausted();
    assert_eq!(provider.calls(), 0);
    assert_eq!(count(db, "SELECT count(*) FROM ai_usage").await, 2);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e6_a_chat_turn_stops_after_the_round_that_reaches_the_budget() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let client = json!({ "input": { "kind": "company", "name": "Fictional Bakery BV" } });
    let block =
        json!({ "type": "tool_use", "id": "tu_1", "name": "clients_create", "input": client });
    let reply = json!({ "type": "text", "text": "Done." });
    let script = vec![response(block, "tool_use"), response(reply, "end_turn")];
    let provider = Scripted::new(script);
    let app = app(db, provider.clone(), 100);
    let owner = Owner::register(&app).await;
    spend(db, &owner, 60, "now()").await;
    owner
        .post(CHAT, json!({ "message": "Add the bakery" }))
        .await
        .exhausted();
    assert_eq!(provider.calls(), 1);
    let sql = "SELECT count(*) FROM ai_usage \
               WHERE rounds = 1 AND input_tokens = 30 AND output_tokens = 10";
    assert_eq!(count(db, sql).await, 1);
    assert_eq!(count(db, "SELECT count(*) FROM ai_proposals").await, 0);
    test_db.drop_db().await.unwrap();
}
