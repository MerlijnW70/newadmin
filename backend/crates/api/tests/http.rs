#![cfg(test)]

use std::time::Duration;

use api::{ApiError, AppState, apply_layers, build_router};
use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{Request, StatusCode, header};
use axum::response::Response;
use axum::routing::{get, post};
use config::{AppIdentity, Settings};
use http_body_util::BodyExt;
use kernel::AppError;
use kernel::codes::REQUIRED;
use serde_json::Value;
use tower::ServiceExt;

const SECURITY_HEADERS: [(&str, &str); 6] = [
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    ("referrer-policy", "no-referrer"),
    (
        "content-security-policy",
        "default-src 'none'; frame-ancestors 'none'; sandbox",
    ),
    ("cross-origin-resource-policy", "same-origin"),
    ("cache-control", "no-store"),
];

fn settings(pairs: &[(&str, &str)]) -> Settings {
    let owned: Vec<(String, String)> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    Settings::from_lookup(&move |name: &str| {
        owned
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    })
    .unwrap()
}

fn state(settings: Settings) -> AppState {
    AppState::new(
        AppIdentity {
            name: "Test App".into(),
            slug: "test-app".into(),
        },
        settings,
        None,
    )
}

fn app() -> Router {
    build_router(state(settings(&[])))
}

async fn fail_internal() -> Result<(), ApiError> {
    Err(AppError::Internal("db password=secret".into()).into())
}

async fn fail_validation() -> Result<(), ApiError> {
    Err(ApiError(AppError::Validation {
        fields: vec![kernel::FieldError {
            field: "email".into(),
            code: REQUIRED,
            detail: None,
            message: "Email is required".into(),
        }],
    }))
}

async fn explode() -> &'static str {
    Vec::<&'static str>::new()[0]
}

async fn slow() -> &'static str {
    tokio::time::sleep(Duration::from_secs(5)).await;
    "late"
}

fn test_app(mut settings: Settings) -> Router {
    settings.request_timeout = Duration::from_millis(50);
    let state = state(settings);
    let routes = Router::new()
        .route(
            "/echo",
            post(|body: Bytes| async move { body.len().to_string() }),
        )
        .route("/internal", get(fail_internal))
        .route("/validation", get(fail_validation))
        .route("/panic", get(explode))
        .route("/slow", get(slow));
    apply_layers(routes, &state)
}

async fn send(app: &Router, request: Request<Body>) -> Response {
    app.clone().oneshot(request).await.unwrap()
}

fn get_req(uri: &str) -> Request<Body> {
    Request::builder().uri(uri).body(Body::empty()).unwrap()
}

async fn body_text(response: Response) -> String {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

async fn json_body(response: Response) -> Value {
    serde_json::from_str(&body_text(response).await).unwrap()
}

fn header_of<'a>(response: &'a Response, name: &str) -> Option<&'a str> {
    response
        .headers()
        .get(name)
        .map(|value| value.to_str().unwrap())
}

fn assert_security_headers(response: &Response) {
    for (name, value) in SECURITY_HEADERS {
        assert_eq!(header_of(response, name), Some(value), "{name}");
    }
}

fn request_id_of(response: &Response) -> String {
    header_of(response, "x-request-id").unwrap().to_string()
}

fn assert_uuid(value: &str) {
    assert_eq!(value.len(), 36, "{value}");
    assert_eq!(value.matches('-').count(), 4, "{value}");
    assert_eq!(value.as_bytes()[14], b'4', "{value}");
}

async fn assert_json_error(response: Response, status: StatusCode, code: &str) -> Value {
    assert_eq!(response.status(), status);
    assert_eq!(
        header_of(&response, "content-type"),
        Some("application/json")
    );
    assert_security_headers(&response);
    let request_id = request_id_of(&response);
    let body = json_body(response).await;
    assert_eq!(body["error"]["code"], code);
    assert_eq!(body["error"]["request_id"], request_id.as_str());
    assert!(
        body["error"]["message"]
            .as_str()
            .is_some_and(|m| !m.is_empty())
    );
    body
}

#[tokio::test]
async fn e1_health_returns_ok_with_security_headers_and_no_hsts() {
    let response = send(&app(), get_req("/health")).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_security_headers(&response);
    assert_eq!(header_of(&response, "strict-transport-security"), None);
    assert_uuid(&request_id_of(&response));
    assert_eq!(body_text(response).await, r#"{"status":"ok"}"#);
}

#[tokio::test]
async fn e2_meta_returns_identity_and_version() {
    let response = send(&app(), get_req("/api/v1/meta")).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_security_headers(&response);
    let body = json_body(response).await;
    assert_eq!(body["name"], "Test App");
    assert_eq!(body["slug"], "test-app");
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(body["business_time_zone"], kernel::date::BUSINESS_TZ);
    assert_eq!(body["business_time_zone"], "Europe/Amsterdam");
}

#[tokio::test]
async fn e3_unknown_path_is_a_json_404() {
    let response = send(&app(), get_req("/nope")).await;
    assert_uuid(&request_id_of(&response));
    let body = assert_json_error(response, StatusCode::NOT_FOUND, "not_found").await;
    assert_eq!(body["error"]["message"], "Resource not found");
    assert!(body["error"].get("fields").is_none());
}

#[tokio::test]
async fn e4_wrong_method_is_a_json_405() {
    let request = Request::builder()
        .method("POST")
        .uri("/health")
        .body(Body::empty())
        .unwrap();
    let response = send(&app(), request).await;
    let body = assert_json_error(
        response,
        StatusCode::METHOD_NOT_ALLOWED,
        "method_not_allowed",
    )
    .await;
    assert_eq!(body["error"]["message"], "Method not allowed");
}

fn echo(len: usize, with_length: bool) -> Request<Body> {
    let builder = Request::builder().method("POST").uri("/echo");
    let builder = if with_length {
        builder.header(header::CONTENT_LENGTH, len)
    } else {
        builder
    };
    builder.body(Body::from(vec![b'x'; len])).unwrap()
}

#[tokio::test]
async fn e5_oversized_body_is_a_json_413() {
    let app = test_app(settings(&[("APP_BODY_LIMIT_BYTES", "1024")]));
    for with_length in [true, false] {
        let response = send(&app, echo(1025, with_length)).await;
        let body =
            assert_json_error(response, StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large").await;
        assert_eq!(body["error"]["message"], "Request body too large");
        let response = send(&app, echo(1024, with_length)).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body_text(response).await, "1024");
    }
}

#[tokio::test]
async fn body_limit_allows_bodies_above_the_axum_default() {
    let app = test_app(settings(&[("APP_BODY_LIMIT_BYTES", "4194304")]));
    let response = send(&app, echo(3 * 1024 * 1024, false)).await;
    assert_eq!(response.status(), StatusCode::OK);
}

fn with_request_id(value: &str) -> Request<Body> {
    Request::builder()
        .uri("/health")
        .header("x-request-id", value)
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn e6_valid_request_id_is_echoed() {
    let app = app();
    let response = send(&app, with_request_id("abc-123")).await;
    assert_eq!(request_id_of(&response), "abc-123");
    let sixty_four = "a".repeat(64);
    let response = send(&app, with_request_id(&sixty_four)).await;
    assert_eq!(request_id_of(&response), sixty_four);
}

#[tokio::test]
async fn e6_invalid_request_id_is_replaced() {
    let app = app();
    for value in ["<script>", &"a".repeat(65), "a b"] {
        let response = send(&app, with_request_id(value)).await;
        let id = request_id_of(&response);
        assert_ne!(id, value);
        assert_uuid(&id);
    }
}

#[tokio::test]
async fn e6_request_id_appears_in_error_bodies() {
    let request = Request::builder()
        .uri("/nope")
        .header("x-request-id", "trace-42")
        .body(Body::empty())
        .unwrap();
    let response = send(&app(), request).await;
    assert_eq!(request_id_of(&response), "trace-42");
    let body = json_body(response).await;
    assert_eq!(body["error"]["request_id"], "trace-42");
}

#[tokio::test]
async fn generated_request_ids_differ_per_request() {
    let app = app();
    let first = request_id_of(&send(&app, get_req("/health")).await);
    let second = request_id_of(&send(&app, get_req("/health")).await);
    assert_ne!(first, second);
}

#[tokio::test]
async fn e7_production_adds_hsts() {
    let app = build_router(state(settings(&[("APP_ENV", "production")])));
    for uri in ["/health", "/nope"] {
        let response = send(&app, get_req(uri)).await;
        assert_security_headers(&response);
        assert_eq!(
            header_of(&response, "strict-transport-security"),
            Some("max-age=63072000; includeSubDomains")
        );
    }
}

#[tokio::test]
async fn test_environment_has_no_hsts() {
    let app = build_router(state(settings(&[("APP_ENV", "test")])));
    let response = send(&app, get_req("/health")).await;
    assert_eq!(header_of(&response, "strict-transport-security"), None);
}

#[tokio::test]
async fn e8_internal_error_hides_its_detail() {
    let app = test_app(settings(&[]));
    let response = send(&app, get_req("/internal")).await;
    let request_id = request_id_of(&response);
    let text = body_text(response).await;
    assert!(!text.contains("secret"), "{text}");
    let body: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["error"]["code"], "internal");
    assert_eq!(body["error"]["message"], "Internal server error");
    assert_eq!(body["error"]["request_id"], request_id.as_str());
    let response = send(&app, get_req("/internal")).await;
    assert_json_error(response, StatusCode::INTERNAL_SERVER_ERROR, "internal").await;
}

#[tokio::test]
async fn validation_errors_include_fields() {
    let app = test_app(settings(&[]));
    let response = send(&app, get_req("/validation")).await;
    let body = assert_json_error(
        response,
        StatusCode::UNPROCESSABLE_ENTITY,
        "validation_failed",
    )
    .await;
    assert_eq!(body["error"]["fields"][0]["field"], "email");
    assert_eq!(body["error"]["fields"][0]["code"], "required");
}

#[tokio::test]
async fn e9_panic_becomes_json_500_and_service_continues() {
    let app = test_app(settings(&[]));
    let response = send(&app, get_req("/panic")).await;
    let body = assert_json_error(response, StatusCode::INTERNAL_SERVER_ERROR, "internal").await;
    assert_eq!(body["error"]["message"], "Internal server error");
    let response = send(&app, get_req("/echo")).await;
    assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    let response = send(&app, echo(3, true)).await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn slow_handler_times_out_with_json_408() {
    let app = test_app(settings(&[]));
    let response = send(&app, get_req("/slow")).await;
    let body = assert_json_error(response, StatusCode::REQUEST_TIMEOUT, "timeout").await;
    assert_eq!(body["error"]["message"], "Request timed out");
}

#[tokio::test]
async fn timeout_comes_from_settings() {
    let app = build_router(state(settings(&[("APP_REQUEST_TIMEOUT_SECS", "1")])));
    let response = send(&app, get_req("/health")).await;
    assert_eq!(response.status(), StatusCode::OK);
}
