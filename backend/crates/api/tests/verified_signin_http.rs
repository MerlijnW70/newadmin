#![cfg(test)]

use std::net::SocketAddr;

use api::{AppState, build_router};
use auth::testing::TEST_ORIGIN;
use auth::{Token, deliver_due};
use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, header};
use config::{AppIdentity, DataKey, Settings, WebauthnSettings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use mail_transport::{Mailbox, MemoryMailer};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

const TEST_KEY: &str = "dGVzdC1rZXktdGVzdC1rZXktdGVzdC1rZXktdGVzdCE=";
const REGISTER: &str = "/api/v1/auth/register";
const LOGIN: &str = "/api/v1/auth/login";
const VERIFY: &str = "/api/v1/auth/verify-email";
const RESET: &str = "/api/v1/auth/password-reset";
const CONFIRM: &str = "/api/v1/auth/password-reset/confirm";
const WHOAMI: &str = "/api/v1/agent/whoami";
const ANN: &str = "ann@example.com";
const PASSWORD: &str = "correct horse battery";

fn router(db: &Db) -> Router {
    let mut settings =
        Settings::from_lookup(&|name: &str| (name == "APP_DATA_KEY").then(|| TEST_KEY.into()))
            .unwrap();
    let webauthn = WebauthnSettings::parse(TEST_ORIGIN, None, "Test App").unwrap();
    settings.webauthn = Some(webauthn);
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    build_router(AppState::new(identity, settings, Some(db.clone())))
}

struct Reply {
    status: u16,
    cookies: usize,
    body: Value,
}

async fn send(app: &Router, method: &str, uri: &str, bearer: &str, body: Value) -> Reply {
    let mut builder = Request::builder().method(method).uri(uri);
    if !bearer.is_empty() {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {bearer}"));
    }
    let body = if body.is_null() {
        Body::empty()
    } else {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(body.to_string())
    };
    let mut request = builder.body(body).unwrap();
    let peer: SocketAddr = "198.51.100.23:5000".parse().unwrap();
    request.extensions_mut().insert(ConnectInfo(peer));
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let cookies = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .count();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Reply {
        status,
        cookies,
        body,
    }
}

async fn post(app: &Router, uri: &str, body: Value) -> Reply {
    send(app, "POST", uri, "", body).await
}

async fn latest_token(db: &Db, path: &str) -> String {
    let mailer = MemoryMailer::new();
    let from = Mailbox::address("noreply@example.com");
    let key = DataKey::parse(TEST_KEY).unwrap();
    deliver_due(db, &key, &mailer, &from).await.unwrap();
    let sent = mailer.sent();
    let body = &sent.last().unwrap().text_body;
    let marker = format!("{TEST_ORIGIN}/{path}#token=");
    let start = body.find(&marker).unwrap() + marker.len();
    body.get(start..)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .to_string()
}

fn credentials() -> Value {
    json!({ "email": ANN, "password": PASSWORD })
}

async fn pending(app: &Router) {
    let body = json!({
        "email": ANN,
        "password": PASSWORD,
        "display_name": "Ann Fictional",
        "organization_name": "Fictional Works",
    });
    assert_eq!(post(app, REGISTER, body).await.status, 202);
}

async fn agent_token(db: &Db) -> String {
    let token = Token::generate();
    let sql = "WITH g AS (INSERT INTO agent_grants \
               (tenant_id, user_id, kind, name, scopes, expires_at) \
               SELECT m.organization_id, m.user_id, 'personal', 'Fictional helper', \
               ARRAY['tools:read'], now() + interval '30 days' FROM memberships m \
               JOIN users u ON u.id = m.user_id WHERE u.email = $2 RETURNING id) \
               INSERT INTO agent_tokens (token_hash, grant_id, kind, expires_at) \
               SELECT $1, g.id, 'access', now() + interval '1 hour' FROM g RETURNING grant_id";
    let _: Uuid = sqlx::query_scalar(sql)
        .bind(token.hash().as_slice())
        .bind(ANN)
        .fetch_one(db.pool())
        .await
        .unwrap();
    format!("agt_{}", token.encode())
}

#[tokio::test]
async fn r5_an_unverified_password_login_is_forbidden() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = router(db);
    pending(&app).await;
    let reply = post(&app, LOGIN, credentials()).await;
    assert_eq!(reply.status, 403);
    assert_eq!(reply.body["error"]["code"], "email_not_verified");
    assert_eq!(reply.cookies, 0);
    let sql = "SELECT count(*) FROM account_mails WHERE kind = 'verify_email'";
    let mails: i64 = sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap();
    assert_eq!(mails, 2);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn r5_a_verified_password_login_signs_in() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = router(db);
    pending(&app).await;
    let token = latest_token(db, "verify-email").await;
    assert_eq!(
        post(&app, VERIFY, json!({ "token": token })).await.status,
        204
    );
    let reply = post(&app, LOGIN, credentials()).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.body["account"]["user"]["email"], ANN);
    assert!(reply.cookies > 0);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e5_a_reset_ends_the_old_agent_token() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = router(db);
    pending(&app).await;
    let agent = agent_token(db).await;
    assert_eq!(
        send(&app, "GET", WHOAMI, &agent, Value::Null).await.status,
        200
    );
    assert_eq!(post(&app, RESET, json!({ "email": ANN })).await.status, 202);
    let token = latest_token(db, "reset-password").await;
    let body = json!({ "token": token, "new_password": "violet river cobalt lantern" });
    assert_eq!(post(&app, CONFIRM, body).await.status, 204);
    let refused = send(&app, "GET", WHOAMI, &agent, Value::Null).await;
    assert_eq!(refused.status, 401);
    assert_eq!(refused.body["error"]["code"], "agent_token_invalid");
    test_db.drop_db().await.unwrap();
}
