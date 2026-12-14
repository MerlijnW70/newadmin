#![cfg(test)]

use std::net::SocketAddr;

use api::{AppState, build_router};
use auth::EventContext;
use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, header};
use config::{AppIdentity, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use kernel::UserId;
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";
const NEW: &str = "fresh staple guitar";
const EMAIL: &str = "ann@example.com";
const SESSIONS: &str = "/api/v1/account/sessions";
const DEVICES: &str = "/api/v1/account/devices";
const EVENTS: &str = "/api/v1/account/security-events";
const PASSWORD_PATH: &str = "/api/v1/account/password";
const OTHERS: &str = "/api/v1/account/sessions/revoke-others";
const NO: Value = Value::Null;

fn app(db: &Db) -> Router {
    let settings = Settings::from_lookup(&|_: &str| None).unwrap();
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
    device: String,
}

impl Who {
    fn of(reply: &Reply) -> Who {
        let device = reply.set_cookies.iter().any(|c| c.starts_with("device="));
        Who {
            session: reply.cookie("session"),
            csrf: reply.body["csrf_token"].as_str().unwrap().to_string(),
            device: if device {
                reply.cookie("device")
            } else {
                String::new()
            },
        }
    }

    fn without_csrf(&self) -> Who {
        Who {
            csrf: String::new(),
            ..self.clone()
        }
    }
}

async fn send(app: &Router, method: &str, uri: &str, who: &Who, body: Value, peer: &str) -> Reply {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::USER_AGENT, "Fictional/4.0");
    if !who.session.is_empty() {
        let cookie = format!("session={}; device={}", who.session, who.device);
        builder = builder.header(header::COOKIE, cookie);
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
    let peer: SocketAddr = format!("{peer}:5000").parse().unwrap();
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

async fn register(app: &Router, email: &str) -> Who {
    let body = json!({ "email": email, "password": PASSWORD,
        "display_name": "Ann Fictional", "organization_name": "Fictional Works" });
    let reply = send(
        app,
        "POST",
        "/api/v1/auth/register",
        &Who::default(),
        body,
        "192.0.2.1",
    )
    .await;
    assert_eq!(reply.status, 201, "{}", reply.body);
    Who::of(&reply)
}

async fn login(app: &Router, who: &Who, password: &str, peer: &str) -> Reply {
    let body = json!({ "email": EMAIL, "password": password });
    send(app, "POST", "/api/v1/auth/login", who, body, peer).await
}

async fn signed_in(app: &Router, who: &Who, peer: &str) -> Who {
    let reply = login(app, who, PASSWORD, peer).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    Who::of(&reply)
}

fn items(reply: &Reply) -> Vec<Value> {
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.body["items"].as_array().unwrap().clone()
}

async fn user_id(db: &Db, email: &str) -> UserId {
    let sql = "SELECT id FROM users WHERE email = $1";
    let id: Uuid = sqlx::query_scalar(sql)
        .bind(email)
        .fetch_one(db.pool())
        .await
        .unwrap();
    UserId::from_uuid(id)
}

#[tokio::test]
async fn e4_sessions_are_listed_and_revoked_over_http() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = app(db);
    let registered = register(&app, EMAIL).await;
    let a = signed_in(&app, &registered, "198.51.100.1").await;
    let b = signed_in(&app, &Who::default(), "203.0.113.2").await;
    let list = items(&send(&app, "GET", SESSIONS, &a, NO, "198.51.100.1").await);
    assert_eq!(list.len(), 2);
    let current: Vec<&Value> = list.iter().filter(|s| s["current"] == true).collect();
    assert_eq!(current.len(), 1);
    assert_eq!(current[0]["ip"], "198.51.100.1");
    assert_eq!(current[0]["user_agent"], "Fictional/4.0");
    let other = list.iter().find(|s| s["current"] == false).unwrap();
    assert_eq!(other["ip"], "203.0.113.2");
    let other_uri = format!("{SESSIONS}/{}", other["id"].as_str().unwrap());
    let own_uri = format!("{SESSIONS}/{}", current[0]["id"].as_str().unwrap());
    let revoked = send(&app, "DELETE", &other_uri, &a, NO, "198.51.100.1").await;
    assert_eq!(revoked.status, 204, "{}", revoked.body);
    send(&app, "GET", SESSIONS, &b, NO, "203.0.113.2")
        .await
        .fails(401, "unauthorized");
    let again = send(&app, "DELETE", &other_uri, &a, NO, "198.51.100.1").await;
    again.fails(404, "not_found");
    let itself = send(&app, "DELETE", &own_uri, &a, NO, "198.51.100.1").await;
    itself.fails(409, "session_is_current");
    let user = user_id(db, EMAIL).await;
    let elsewhere = EventContext::new("192.0.2.30".parse().unwrap(), None, false);
    auth::create_session(db, user, None, &elsewhere, None)
        .await
        .unwrap();
    let others = send(&app, "POST", OTHERS, &a, NO, "198.51.100.1").await;
    assert_eq!(
        (others.status, &others.body),
        (200, &json!({ "revoked": 1 }))
    );
    let log = send(&app, "GET", EVENTS, &a, NO, "198.51.100.1").await;
    let entries = items(&log);
    let kinds: Vec<&str> = entries
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    let expected = [
        "sessions_revoked",
        "session_revoked",
        "login_succeeded",
        "device_trusted",
        "login_succeeded",
        "device_trusted",
    ];
    assert_eq!(kinds, expected);
    assert_eq!(log.body["items"][0]["ip"], "198.51.100.1");
    assert_eq!(log.body["items"][0]["user_agent"], "Fictional/4.0");
    assert_eq!(log.body["items"][0]["device"], true);
    assert_eq!(log.body["next_before_id"], Value::Null);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn every_route_needs_a_session_and_writes_need_csrf() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = app(db);
    let who = register(&app, EMAIL).await;
    let id = Uuid::new_v4();
    let session_uri = format!("{SESSIONS}/{id}");
    let device_uri = format!("{DEVICES}/{id}");
    let change = json!({ "current_password": PASSWORD, "new_password": NEW });
    let writes = [
        ("PUT", PASSWORD_PATH, change.clone()),
        ("DELETE", session_uri.as_str(), NO),
        ("POST", OTHERS, NO),
        ("DELETE", device_uri.as_str(), NO),
    ];
    let reads = [("GET", SESSIONS), ("GET", DEVICES), ("GET", EVENTS)];
    let anonymous = Who::default();
    for (method, uri, body) in writes.iter().cloned() {
        let reply = send(&app, method, uri, &anonymous, body.clone(), "192.0.2.1").await;
        reply.fails(401, "unauthorized");
        let reply = send(&app, method, uri, &who.without_csrf(), body, "192.0.2.1").await;
        reply.fails(403, "csrf_failed");
    }
    for (method, uri) in reads {
        let reply = send(&app, method, uri, &anonymous, NO, "192.0.2.1").await;
        reply.fails(401, "unauthorized");
        let reply = send(&app, method, uri, &who.without_csrf(), NO, "192.0.2.1").await;
        assert_eq!(reply.status, 200, "{uri}");
    }
    let unknown = send(&app, "DELETE", &session_uri, &who, NO, "192.0.2.1").await;
    unknown.fails(404, "not_found");
    let unknown = send(&app, "DELETE", &device_uri, &who, NO, "192.0.2.1").await;
    unknown.fails(404, "not_found");
    let bad = format!("{SESSIONS}/not-a-uuid");
    send(&app, "DELETE", &bad, &who, NO, "192.0.2.1")
        .await
        .fails(400, "invalid_id");
    let bad = format!("{DEVICES}/not-a-uuid");
    send(&app, "DELETE", &bad, &who, NO, "192.0.2.1")
        .await
        .fails(400, "invalid_id");
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn the_password_is_changed_over_http() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = app(db);
    let first = register(&app, EMAIL).await;
    let second = signed_in(&app, &Who::default(), "198.51.100.5").await;
    let wrong = json!({ "current_password": "wrong password!", "new_password": NEW });
    let reply = send(&app, "PUT", PASSWORD_PATH, &first, wrong, "192.0.2.1").await;
    reply.fails(422, "validation_failed");
    assert_eq!(
        reply.body["error"]["fields"][0]["field"],
        "current_password"
    );
    assert_eq!(
        reply.body["error"]["fields"][0]["code"],
        "current_password_invalid"
    );
    let same = json!({ "current_password": PASSWORD, "new_password": PASSWORD });
    let reply = send(&app, "PUT", PASSWORD_PATH, &first, same, "192.0.2.1").await;
    reply.fails(422, "validation_failed");
    assert_eq!(
        reply.body["error"]["fields"][0]["code"],
        "password_unchanged"
    );
    let change = json!({ "current_password": PASSWORD, "new_password": NEW });
    let reply = send(&app, "PUT", PASSWORD_PATH, &first, change, "192.0.2.1").await;
    assert_eq!(reply.status, 204, "{}", reply.body);
    assert_eq!(
        send(&app, "GET", SESSIONS, &first, NO, "192.0.2.1")
            .await
            .status,
        200
    );
    let gone = send(&app, "GET", SESSIONS, &second, NO, "198.51.100.5").await;
    gone.fails(401, "unauthorized");
    login(&app, &Who::default(), PASSWORD, "198.51.100.6")
        .await
        .fails(401, "unauthorized");
    assert_eq!(
        login(&app, &Who::default(), NEW, "198.51.100.6")
            .await
            .status,
        200
    );
    let sql = "SELECT host(ip) || ' ' || user_agent || ' ' || (device_hash IS NULL)::text \
               FROM sessions ORDER BY seq LIMIT 1";
    let first_row: String = sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap();
    assert_eq!(first_row, "192.0.2.1 Fictional/4.0 true");
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn devices_and_events_are_served_over_http() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = app(db);
    register(&app, "bob@example.com").await;
    let bob = signed_in_as(&app, "bob@example.com").await;
    register(&app, EMAIL).await;
    let one = signed_in(&app, &Who::default(), "198.51.100.1").await;
    let two = signed_in(&app, &Who::default(), "198.51.100.2").await;
    let list = items(&send(&app, "GET", DEVICES, &two, NO, "198.51.100.2").await);
    assert_eq!(list.len(), 2);
    assert_eq!(list.iter().filter(|d| d["current"] == true).count(), 1);
    let mine = list.iter().find(|d| d["current"] == false).unwrap();
    let theirs = items(&send(&app, "GET", DEVICES, &bob, NO, "198.51.100.3").await);
    let foreign = format!("{DEVICES}/{}", theirs[0]["id"].as_str().unwrap());
    let reply = send(&app, "DELETE", &foreign, &two, NO, "198.51.100.2").await;
    reply.fails(404, "not_found");
    let uri = format!("{DEVICES}/{}", mine["id"].as_str().unwrap());
    let reply = send(&app, "DELETE", &uri, &two, NO, "198.51.100.2").await;
    assert_eq!(reply.status, 204, "{}", reply.body);
    assert_eq!(
        items(&send(&app, "GET", DEVICES, &two, NO, "198.51.100.2").await).len(),
        1
    );
    assert_eq!(
        send(&app, "GET", SESSIONS, &one, NO, "198.51.100.1")
            .await
            .status,
        200
    );
    let page = send(
        &app,
        "GET",
        &format!("{EVENTS}?limit=2"),
        &two,
        NO,
        "198.51.100.2",
    )
    .await;
    let first = items(&page);
    assert_eq!(first.len(), 2);
    assert_eq!(first[0]["kind"], "device_revoked");
    let next = page.body["next_before_id"].as_i64().unwrap();
    assert_eq!(next, first[1]["id"].as_i64().unwrap());
    let uri = format!("{EVENTS}?before_id={next}&limit=200");
    let rest = items(&send(&app, "GET", &uri, &two, NO, "198.51.100.2").await);
    assert_eq!(rest.len(), 3);
    assert!(rest.iter().all(|e| e["id"].as_i64().unwrap() < next));
    test.drop_db().await.unwrap();
}

async fn signed_in_as(app: &Router, email: &str) -> Who {
    let body = json!({ "email": email, "password": PASSWORD });
    let reply = send(
        app,
        "POST",
        "/api/v1/auth/login",
        &Who::default(),
        body,
        "198.51.100.3",
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    Who::of(&reply)
}
