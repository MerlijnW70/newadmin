#![cfg(test)]

use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use config::{AppIdentity, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const SECRET_URL: &str = "postgres://app:s3cret@db.internal:5999/appdb";

fn app(db: Option<Db>) -> Router {
    let settings = Settings::from_lookup(&|name: &str| {
        (name == "APP_DATABASE_URL").then(|| SECRET_URL.to_string())
    })
    .unwrap();
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    build_router(AppState::new(identity, settings, db))
}

async fn get_ready(app: Router) -> (StatusCode, String) {
    let request = Request::builder()
        .uri("/ready")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

fn assert_unavailable(status: StatusCode, text: &str) {
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let body: Value = serde_json::from_str(text).unwrap();
    assert_eq!(body["error"]["code"], "unavailable");
    assert_eq!(body["error"]["message"], "Service unavailable");
    for detail in [
        "postgres",
        "s3cret",
        "db.internal",
        "5999",
        "127.0.0.1",
        "55432",
    ] {
        assert!(!text.contains(detail), "{detail} in {text}");
    }
}

#[tokio::test]
async fn e5_ready_with_a_working_database_is_ok() {
    let test_db = TestDb::create().await.unwrap();
    let (status, text) = get_ready(app(Some(test_db.db().clone()))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({ "status": "ready" })
    );
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e6_ready_without_a_database_is_a_json_503() {
    let (status, text) = get_ready(app(None)).await;
    assert_unavailable(status, &text);
}

#[tokio::test]
async fn e6_ready_with_a_failing_database_is_a_json_503() {
    let test_db = TestDb::create().await.unwrap();
    let closed = test_db.db().clone();
    closed.pool().close().await;
    let (status, text) = get_ready(app(Some(closed))).await;
    assert_unavailable(status, &text);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn health_does_not_check_the_database() {
    let request = Request::builder()
        .uri("/health")
        .body(Body::empty())
        .unwrap();
    let response = app(None).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}
