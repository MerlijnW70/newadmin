#![cfg(test)]

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};

use api::{AppState, build_router};
use auth::throttle::{email_ip_key, ip_key};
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
const WRONG: &str = "wrong password!";
const EMAIL: &str = "ann@example.com";
const STRICT: &str = "HttpOnly; SameSite=Strict; Path=/; Max-Age=31536000";

fn app(db: &Db, pairs: &[(&str, &str)]) -> Router {
    let pairs: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let settings = Settings::from_lookup(&|name: &str| pairs.get(name).cloned()).unwrap();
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
    fn cookie(&self, name: &str) -> Option<String> {
        let prefix = format!("{name}=");
        let found = self.set_cookies.iter().find(|c| c.starts_with(&prefix))?;
        Some(
            found
                .get(prefix.len()..)
                .unwrap()
                .split(';')
                .next()?
                .to_string(),
        )
    }
}

struct Call<'a> {
    uri: &'a str,
    body: Value,
    peer: &'a str,
    headers: Vec<(&'a str, String)>,
}

async fn send(app: &Router, call: Call<'_>) -> Reply {
    let mut builder = Request::builder().method("POST").uri(call.uri);
    for (name, value) in call.headers {
        builder = builder.header(name, value);
    }
    let body = match call.body {
        Value::Null => Body::empty(),
        body => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(body.to_string())
        }
    };
    let mut request = builder.body(body).unwrap();
    let peer: SocketAddr = call.peer.parse().unwrap();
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

async fn login(app: &Router, password: &str, headers: Vec<(&str, String)>) -> Reply {
    let body = json!({ "email": EMAIL, "password": password });
    let peer = "198.51.100.1:5000";
    let uri = "/api/v1/auth/login";
    send(
        app,
        Call {
            uri,
            body,
            peer,
            headers,
        },
    )
    .await
}

async fn register(app: &Router) {
    let body = json!({ "email": EMAIL, "password": PASSWORD, "display_name": "Ann Fictional",
        "organization_name": "Fictional Works" });
    let (uri, peer, headers) = ("/api/v1/auth/register", "192.0.2.1:5000", vec![]);
    assert_eq!(
        send(
            app,
            Call {
                uri,
                body,
                peer,
                headers
            }
        )
        .await
        .status,
        201
    );
}

async fn count(db: &Db, sql: &str, key: [u8; 32]) -> i64 {
    let query = sqlx::query_scalar(sql).bind(key.to_vec());
    query.fetch_one(db.pool()).await.unwrap()
}

async fn events(db: &Db) -> String {
    let sql = "SELECT string_agg(kind || ' ' || device || ' ' || host(ip) || ' ' \
               || coalesce(user_agent, '-'), ', ' ORDER BY id) FROM auth_events";
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

fn forwarded() -> Vec<(&'static str, String)> {
    vec![("x-forwarded-for", "203.0.113.9, 198.51.100.1".to_string())]
}

#[tokio::test]
async fn e4_a_trusted_proxy_forwards_the_client_ip() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let ip = |text: &str| text.parse::<IpAddr>().unwrap();
    let by_ip = "SELECT count(*) FROM login_attempts WHERE scope = 'ip' AND key_hash = $1";
    let by_pair = "SELECT count(*) FROM login_attempts WHERE scope = 'email_ip' AND key_hash = $1";
    let proxied = app(db, &[("APP_TRUSTED_PROXIES", "198.51.100.1")]);
    assert_eq!(login(&proxied, WRONG, forwarded()).await.status, 401);
    assert_eq!(count(db, by_ip, ip_key(ip("203.0.113.9"))).await, 1);
    assert_eq!(
        count(db, by_pair, email_ip_key(EMAIL, ip("203.0.113.9"))).await,
        1
    );
    assert_eq!(count(db, by_ip, ip_key(ip("198.51.100.1"))).await, 0);
    let direct = app(db, &[]);
    assert_eq!(login(&direct, WRONG, forwarded()).await.status, 401);
    assert_eq!(count(db, by_ip, ip_key(ip("198.51.100.1"))).await, 1);
    assert_eq!(count(db, by_ip, ip_key(ip("203.0.113.9"))).await, 1);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e5_the_device_cookie_survives_logout_and_is_reused() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let app = app(db, &[]);
    register(&app).await;
    let agent = format!("Fictional/1.0 {}", "x".repeat(250));
    let first = login(&app, PASSWORD, vec![("user-agent", agent)]).await;
    assert_eq!(first.status, 200);
    let device = first.cookie("device").unwrap();
    assert_eq!(device.len(), 43);
    assert_eq!(first.set_cookies[2], format!("device={device}; {STRICT}"));
    let session = first.cookie("session").unwrap();
    let csrf = first.body["csrf_token"].as_str().unwrap().to_string();
    let cookie = format!("session={session}; device={device}");
    let headers = vec![("cookie", cookie), ("x-csrf-token", csrf)];
    let (uri, peer) = ("/api/v1/auth/logout", "192.0.2.2:5000");
    let out = send(
        &app,
        Call {
            uri,
            body: Value::Null,
            peer,
            headers,
        },
    )
    .await;
    assert_eq!(out.status, 204);
    assert_eq!(out.set_cookies.len(), 2);
    assert!(out.cookie("device").is_none());
    let second = login(&app, PASSWORD, vec![("cookie", format!("device={device}"))]).await;
    assert_eq!(second.status, 200);
    assert_eq!(second.set_cookies.len(), 2);
    assert!(second.cookie("device").is_none());
    let devices = "SELECT count(*) FROM trusted_devices";
    let devices: i64 = sqlx::query_scalar(devices)
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(devices, 1);
    let x200 = format!("Fictional/1.0 {}", "x".repeat(186));
    let expected = format!(
        "device_trusted false 198.51.100.1 {x200}, login_succeeded false 198.51.100.1 {x200}, \
         logout true 192.0.2.2 -, login_succeeded true 198.51.100.1 -"
    );
    assert_eq!(events(db).await, expected);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e5_production_uses_a_host_prefixed_secure_device_cookie() {
    let test = TestDb::create().await.unwrap();
    let db = test.db();
    let pairs = [("APP_ENV", "production"), ("APP_ALLOW_SIGNUP", "true")];
    let app = app(db, &pairs);
    register(&app).await;
    let first = login(&app, PASSWORD, vec![]).await;
    let device = first.cookie("__Host-device").unwrap();
    assert_eq!(
        first.set_cookies[2],
        format!("__Host-device={device}; {STRICT}; Secure")
    );
    let plain = login(&app, PASSWORD, vec![("cookie", format!("device={device}"))]).await;
    assert!(plain.cookie("__Host-device").is_some());
    let cookie = format!("__Host-device={device}");
    let reused = login(&app, PASSWORD, vec![("cookie", cookie)]).await;
    assert_eq!((reused.status, reused.set_cookies.len()), (200, 2));
    test.drop_db().await.unwrap();
}
