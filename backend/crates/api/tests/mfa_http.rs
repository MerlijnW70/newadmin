#![cfg(test)]

use std::net::SocketAddr;

use api::{AppState, build_router};
use auth::mfa::current_step;
use auth::totp::{base32_decode, format_code, totp};
use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, header};
use config::{AppIdentity, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";
const EMAIL: &str = "ann@example.com";
const TEST_KEY: &str = "dGVzdC1rZXktdGVzdC1rZXktdGVzdC1rZXktdGVzdCE=";
const STATUS: &str = "/api/v1/account/mfa";
const TOTP: &str = "/api/v1/account/mfa/totp";
const CONFIRM: &str = "/api/v1/account/mfa/totp/confirm";
const DISABLE: &str = "/api/v1/account/mfa/totp/disable";
const RECOVERY: &str = "/api/v1/account/mfa/recovery-codes";
const LOGIN: &str = "/api/v1/auth/login";
const LOGIN_MFA: &str = "/api/v1/auth/login/mfa";
const NO: Value = Value::Null;

fn app(db: &Db, with_key: bool) -> Router {
    let settings = Settings::from_lookup(&move |name: &str| {
        (with_key && name == "APP_DATA_KEY").then(|| TEST_KEY.to_string())
    })
    .unwrap();
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    build_router(AppState::new(identity, settings, Some(db.clone())))
}

struct Reply {
    status: u16,
    set_cookies: Vec<String>,
    body: Value,
}

impl Reply {
    fn cookie(&self, name: &str) -> String {
        let prefix = format!("{name}=");
        let found = self.set_cookies.iter().find(|c| c.starts_with(&prefix));
        let value = found.unwrap().get(prefix.len()..).unwrap();
        value.split(';').next().unwrap().to_string()
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.body);
        assert_eq!(self.body["error"]["code"], code, "{}", self.body);
    }
}

#[derive(Clone, Default)]
struct Who {
    session: String,
    csrf: String,
}

impl Who {
    fn of(reply: &Reply) -> Who {
        Who {
            session: reply.cookie("session"),
            csrf: reply.body["csrf_token"].as_str().unwrap().to_string(),
        }
    }

    fn without_csrf(&self) -> Who {
        Who {
            csrf: String::new(),
            ..self.clone()
        }
    }
}

async fn send(app: &Router, method: &str, uri: &str, who: &Who, body: Value) -> Reply {
    let mut builder = Request::builder().method(method).uri(uri);
    if !who.session.is_empty() {
        builder = builder.header(header::COOKIE, format!("session={}", who.session));
    }
    if !who.csrf.is_empty() {
        builder = builder.header("x-csrf-token", who.csrf.clone());
    }
    let body = match body {
        Value::Null => Body::empty(),
        body => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(body.to_string())
        }
    };
    let mut request = builder.body(body).unwrap();
    let peer: SocketAddr = "198.51.100.60:5000".parse().unwrap();
    request.extensions_mut().insert(ConnectInfo(peer));
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let set_cookies = response.headers().get_all(header::SET_COOKIE).iter();
    let set_cookies = set_cookies
        .map(|v| v.to_str().unwrap().to_string())
        .collect();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Reply {
        status,
        set_cookies,
        body,
    }
}

async fn register(app: &Router) -> Who {
    let body = json!({ "email": EMAIL, "password": PASSWORD,
        "display_name": "Ann Fictional", "organization_name": "Fictional Works" });
    let reply = send(app, "POST", "/api/v1/auth/register", &Who::default(), body).await;
    assert_eq!(reply.status, 201, "{}", reply.body);
    Who::of(&reply)
}

fn code(secret: &[u8; 20], offset: i64) -> String {
    format_code(totp(secret, current_step() + offset))
}

async fn start(app: &Router, who: &Who) -> [u8; 20] {
    let reply = send(app, "POST", TOTP, who, NO).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    let uri = reply.body["otpauth_uri"].as_str().unwrap();
    assert!(uri.starts_with("otpauth://totp/Test%20App:ann%40example.com?secret="));
    let text = reply.body["secret_base32"].as_str().unwrap();
    base32_decode(text).unwrap().try_into().unwrap()
}

async fn enable(app: &Router, who: &Who) -> ([u8; 20], Vec<String>) {
    let secret = start(app, who).await;
    let reply = send(
        app,
        "POST",
        CONFIRM,
        who,
        json!({ "code": code(&secret, 0) }),
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    let codes = reply.body["codes"].as_array().unwrap();
    let codes = codes.iter().map(|c| c.as_str().unwrap().to_string());
    (secret, codes.collect())
}

async fn challenge(app: &Router, who: &Who) -> String {
    let body = json!({ "email": EMAIL, "password": PASSWORD });
    let reply = send(app, "POST", LOGIN, who, body).await;
    assert_eq!(reply.status, 202, "{}", reply.body);
    assert!(reply.set_cookies.is_empty(), "{:?}", reply.set_cookies);
    let object = reply.body.as_object().unwrap();
    assert_eq!(object.len(), 1, "{}", reply.body);
    reply.body["challenge"].as_str().unwrap().to_string()
}

async fn complete(app: &Router, who: &Who, challenge: &str, code: &str) -> Reply {
    let body = json!({ "challenge": challenge, "code": code });
    send(app, "POST", LOGIN_MFA, who, body).await
}

async fn rewind(db: &Db) {
    sqlx::query("UPDATE user_totp SET last_step = NULL")
        .execute(db.pool())
        .await
        .unwrap();
}

#[tokio::test]
async fn r7_the_full_flow_over_http() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = app(db, true);
    let who = register(&app).await;
    let status = send(&app, "GET", STATUS, &who, NO).await;
    let off = json!({ "enabled": false, "pending": false, "recovery_codes_left": 0 });
    assert_eq!((status.status, status.body), (200, off));
    let (secret, codes) = enable(&app, &who).await;
    assert_eq!(codes.len(), 10);
    assert!(
        codes
            .iter()
            .all(|c| c.len() == 19 && c.matches('-').count() == 3)
    );
    let status = send(&app, "GET", STATUS, &who, NO).await;
    let on = json!({ "enabled": true, "pending": false, "recovery_codes_left": 10 });
    assert_eq!(status.body, on);
    let logout = send(&app, "POST", "/api/v1/auth/logout", &who, NO).await;
    assert_eq!(logout.status, 204, "{}", logout.body);
    let token = challenge(&app, &Who::default()).await;
    let reply = complete(&app, &Who::default(), &token, &code(&secret, 1)).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.body["account"]["user"]["email"], EMAIL);
    assert!(reply.body["active_organization_id"].is_string());
    let names: Vec<&str> = reply
        .set_cookies
        .iter()
        .map(|c| c.split('=').next().unwrap())
        .collect();
    assert_eq!(names, ["session", "csrf", "device"]);
    let signed_in = Who::of(&reply);
    let session = send(&app, "GET", "/api/v1/auth/session", &signed_in, NO).await;
    assert_eq!(session.status, 200, "{}", session.body);
    let reused = complete(&app, &Who::default(), &token, &code(&secret, 1)).await;
    reused.fails(401, "unauthorized");
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r7_writes_need_csrf_and_a_session() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = app(db, true);
    let who = register(&app).await;
    let bare = who.without_csrf();
    let bodies = [
        (TOTP, NO),
        (CONFIRM, json!({ "code": "123456" })),
        (
            DISABLE,
            json!({ "current_password": PASSWORD, "code": "123456" }),
        ),
        (RECOVERY, json!({ "code": "123456" })),
    ];
    for (path, body) in bodies.clone() {
        let reply = send(&app, "POST", path, &bare, body).await;
        reply.fails(403, "csrf_failed");
    }
    for (path, body) in bodies {
        let reply = send(&app, "POST", path, &Who::default(), body).await;
        reply.fails(401, "unauthorized");
    }
    send(&app, "GET", STATUS, &Who::default(), NO)
        .await
        .fails(401, "unauthorized");
    let count = "SELECT count(*) FROM user_totp";
    let rows: i64 = sqlx::query_scalar(count)
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(rows, 0);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r7_conflicts_validation_and_recovery_codes() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = app(db, true);
    let who = register(&app).await;
    let early = send(&app, "POST", CONFIRM, &who, json!({ "code": "123456" })).await;
    early.fails(409, "mfa_not_pending");
    let secret = start(&app, &who).await;
    let wrong = format_code((totp(&secret, current_step()) + 500_000) % 1_000_000);
    let refused = send(&app, "POST", CONFIRM, &who, json!({ "code": wrong })).await;
    refused.fails(422, "validation_failed");
    let field = &refused.body["error"]["fields"][0];
    assert_eq!(
        (&field["field"], &field["code"]),
        (&json!("code"), &json!("mfa_code_invalid"))
    );
    let reply = send(
        &app,
        "POST",
        CONFIRM,
        &who,
        json!({ "code": code(&secret, 0) }),
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    send(&app, "POST", TOTP, &who, NO)
        .await
        .fails(409, "mfa_already_enabled");
    rewind(db).await;
    let fresh = send(
        &app,
        "POST",
        RECOVERY,
        &who,
        json!({ "code": code(&secret, 0) }),
    )
    .await;
    assert_eq!(fresh.status, 200, "{}", fresh.body);
    let codes = fresh.body["codes"].as_array().unwrap();
    assert_eq!(codes.len(), 10);
    let body = json!({ "current_password": "wrong password!", "code": codes[0] });
    let bad = send(&app, "POST", DISABLE, &who, body).await;
    bad.fails(422, "validation_failed");
    assert_eq!(
        bad.body["error"]["fields"][0]["code"],
        "current_password_invalid"
    );
    let body = json!({ "current_password": PASSWORD, "code": codes[0] });
    let disabled = send(&app, "POST", DISABLE, &who, body).await;
    assert_eq!((disabled.status, disabled.body), (204, NO));
    let status = send(&app, "GET", STATUS, &who, NO).await;
    let off = json!({ "enabled": false, "pending": false, "recovery_codes_left": 0 });
    assert_eq!(status.body, off);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r7_wrong_codes_are_401_then_429() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = app(db, true);
    let who = register(&app).await;
    let (secret, _) = enable(&app, &who).await;
    let token = challenge(&app, &Who::default()).await;
    let wrong = format_code((totp(&secret, current_step()) + 500_000) % 1_000_000);
    complete(&app, &Who::default(), "not-a-token", &wrong)
        .await
        .fails(401, "unauthorized");
    for _ in 0..5 {
        let reply = complete(&app, &Who::default(), &token, &wrong).await;
        reply.fails(401, "mfa_code_invalid");
    }
    let fresh = challenge(&app, &Who::default()).await;
    let blocked = complete(&app, &Who::default(), &fresh, &code(&secret, 1)).await;
    blocked.fails(429, "rate_limited");
    let status = send(
        &app,
        "POST",
        RECOVERY,
        &who,
        json!({ "code": code(&secret, 1) }),
    )
    .await;
    status.fails(429, "rate_limited");
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r7_a_stale_session_cookie_does_not_block_the_second_factor() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = app(db, true);
    let who = register(&app).await;
    let (secret, _) = enable(&app, &who).await;
    let token = challenge(&app, &who).await;
    let stale = send(&app, "GET", "/api/v1/auth/session", &who, NO).await;
    stale.fails(401, "unauthorized");
    let reply = complete(&app, &who.without_csrf(), &token, &code(&secret, 1)).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e3_without_a_key_setup_and_the_second_factor_are_503() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let keyed = app(db, true);
    let keyless = app(db, false);
    let who = register(&keyed).await;
    send(&keyless, "POST", TOTP, &who, NO)
        .await
        .fails(503, "mfa_unavailable");
    let (secret, _) = enable(&keyed, &who).await;
    let token = challenge(&keyless, &Who::default()).await;
    let reply = complete(&keyless, &Who::default(), &token, &code(&secret, 1)).await;
    reply.fails(503, "mfa_unavailable");
    assert!(reply.set_cookies.is_empty());
    let reply = complete(&keyed, &Who::default(), &token, &code(&secret, 1)).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    test.drop_db().await.unwrap();
}
