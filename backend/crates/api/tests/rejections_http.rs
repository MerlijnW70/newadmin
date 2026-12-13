#![cfg(test)]

use std::collections::HashMap;

use api::error_response::mark_rendered;
use api::extract::{ApiPath, ApiQuery};
use api::{AppState, apply_layers, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use config::{AppIdentity, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use serde::Deserialize;
use serde_json::{Value, json};
use tower::ServiceExt;

const REGISTER: &str = "/api/v1/auth/register";
const LOGIN: &str = "/api/v1/auth/login";
const PASSWORD: &str = "correct horse battery";

#[derive(Deserialize)]
struct Paging {
    limit: u32,
}

struct Reply {
    status: u16,
    content_type: String,
    cookies: Vec<String>,
    body: Value,
    text: String,
}

impl Reply {
    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.text);
        assert_eq!(self.content_type, "application/json", "{}", self.text);
        assert_eq!(self.body["error"]["code"], code, "{}", self.text);
        assert!(
            self.body["error"]["request_id"].is_string(),
            "{}",
            self.text
        );
    }

    fn message(&self) -> &Value {
        &self.body["error"]["message"]
    }

    fn session(&self) -> String {
        let found = self.cookies.iter().find(|c| c.starts_with("session="));
        found.unwrap().split(';').next().unwrap().to_string()
    }
}

fn state(db: Option<Db>, pairs: &[(&str, &str)]) -> AppState {
    let pairs: HashMap<&str, &str> = pairs.iter().copied().collect();
    let lookup = |name: &str| pairs.get(name).map(|v| v.to_string());
    let settings = Settings::from_lookup(&lookup).unwrap();
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    AppState::new(identity, settings, db)
}

fn app(db: &Db, pairs: &[(&str, &str)]) -> Router {
    build_router(state(Some(db.clone()), pairs))
}

fn get_request(uri: &str, cookie: &str) -> Request<Body> {
    let builder = Request::builder().uri(uri);
    let builder = match cookie {
        "" => builder,
        cookie => builder.header(header::COOKIE, cookie),
    };
    builder.body(Body::empty()).unwrap()
}

fn json_request(uri: &str, text: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(text.to_string()))
        .unwrap()
}

async fn send(app: &Router, request: Request<Body>) -> Reply {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let headers = response.headers();
    let text_of = |value: &header::HeaderValue| value.to_str().unwrap().to_string();
    let content_type = headers.get(header::CONTENT_TYPE).map(text_of);
    let cookies = headers.get_all(header::SET_COOKIE).iter().map(text_of);
    let (content_type, cookies) = (content_type.unwrap_or_default(), cookies.collect());
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    Reply {
        status,
        content_type,
        cookies,
        body,
        text,
    }
}

fn signup_body() -> Value {
    json!({
        "email": "ann@example.com",
        "password": PASSWORD,
        "display_name": "Ann",
        "organization_name": "Acme",
    })
}

fn assert_field(reply: &Reply, field: &str) {
    reply.fails(422, "validation_failed");
    let fields =
        json!([{ "field": field, "code": "invalid_value", "message": "This value is not valid" }]);
    assert_eq!(reply.body["error"]["fields"], fields, "{}", reply.text);
}

#[tokio::test]
async fn e1_malformed_json_is_an_invalid_body() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db(), &[]);
    let reply = send(&app, json_request(LOGIN, r#"{"email":"#)).await;
    reply.fails(400, "invalid_body");
    assert_eq!(reply.message(), "The request body could not be read");
    let trailing = r#"{"email":"ann@example.com","password":"x"} x"#;
    send(&app, json_request(LOGIN, trailing))
        .await
        .fails(400, "invalid_body");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_a_wrong_shape_names_the_field() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db(), &[]);
    let mut body = signup_body();
    body["email"] = json!(5);
    let reply = send(&app, json_request(REGISTER, &body.to_string())).await;
    assert_field(&reply, "email");
    let missing = json!({ "email": "ann@example.com", "password": PASSWORD });
    let reply = send(&app, json_request(REGISTER, &missing.to_string())).await;
    assert_field(&reply, "body");
    let reply = send(&app, json_request(REGISTER, r#""text""#)).await;
    assert_field(&reply, "body");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e3_a_bad_id_keeps_invalid_id_and_a_bad_query_is_an_invalid_parameter() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db(), &[]);
    let owner = send(&app, json_request(REGISTER, &signup_body().to_string())).await;
    assert_eq!(owner.status, 201, "{}", owner.text);
    let cookie = owner.session();
    let bad_id = get_request("/api/v1/documents/not-a-uuid", &cookie);
    send(&app, bad_id).await.fails(400, "invalid_id");
    let reply = send(&app, get_request("/api/v1/documents?limit=many", &cookie)).await;
    reply.fails(400, "invalid_parameter");
    assert_eq!(reply.message(), "A path or query value is invalid");
    let reply = send(&app, get_request("/api/v1/documents?limit=5", &cookie)).await;
    assert_eq!(reply.status, 200, "{}", reply.text);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn a_body_over_the_limit_stays_too_large() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db(), &[("APP_BODY_LIMIT_BYTES", "1024")]);
    let large = json!({ "email": "a".repeat(2048), "password": PASSWORD }).to_string();
    let reply = send(&app, json_request(LOGIN, &large)).await;
    reply.fails(413, "payload_too_large");
    test_db.drop_db().await.unwrap();
}

async fn typed(ApiPath(n): ApiPath<u32>, ApiQuery(query): ApiQuery<Paging>) -> String {
    format!("{n}:{}", query.limit)
}

async fn marked() -> Response {
    mark_rendered((StatusCode::BAD_REQUEST, "kept").into_response())
}

fn backstop_app() -> Router {
    let routes = Router::new()
        .route("/bad", get(|| async { (StatusCode::BAD_REQUEST, "x") }))
        .route(
            "/unprocessable",
            get(|| async { (StatusCode::UNPROCESSABLE_ENTITY, "y") }),
        )
        .route("/conflict", get(|| async { (StatusCode::CONFLICT, "z") }))
        .route("/typed/{n}", get(typed))
        .route("/marked", get(marked));
    apply_layers(routes, &state(None, &[]))
}

#[tokio::test]
async fn typed_paths_and_queries_reject_values_that_do_not_parse() {
    let app = backstop_app();
    let ok = send(&app, get_request("/typed/7?limit=2", "")).await;
    assert_eq!((ok.status, ok.text.as_str()), (200, "7:2"));
    for uri in ["/typed/seven?limit=2", "/typed/7?limit=two", "/typed/7"] {
        let reply = send(&app, get_request(uri, "")).await;
        reply.fails(400, "invalid_parameter");
    }
}

#[tokio::test]
async fn a_marked_bad_request_is_left_alone() {
    let reply = send(&backstop_app(), get_request("/marked", "")).await;
    assert_eq!((reply.status, reply.text.as_str()), (400, "kept"));
}

#[tokio::test]
async fn e4_a_bare_bad_request_is_rendered_as_an_error_response() {
    let app = backstop_app();
    for uri in ["/bad", "/unprocessable"] {
        let reply = send(&app, get_request(uri, "")).await;
        reply.fails(400, "invalid_body");
        assert_eq!(reply.message(), "The request body could not be read");
    }
    let reply = send(&app, get_request("/conflict", "")).await;
    assert_eq!((reply.status, reply.text.as_str()), (409, "z"));
}
