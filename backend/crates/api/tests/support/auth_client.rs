use std::collections::HashMap;

use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use config::{AppIdentity, Settings};
use db::Db;
use http_body_util::BodyExt;
use kernel::{TenantId, UserId};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

pub const PASSWORD: &str = "correct horse battery";
pub const WRONG: &str = "wrong password!";
pub const ATTRS: &str = "SameSite=Lax; Path=/; Max-Age=2592000";
pub const REGISTER: &str = "/api/v1/auth/register";
pub const LOGIN: &str = "/api/v1/auth/login";
pub const LOGOUT: &str = "/api/v1/auth/logout";
pub const SESSION: &str = "/api/v1/auth/session";
pub const SWITCH: &str = "/api/v1/auth/switch-organization";
pub const NO: Value = Value::Null;

pub fn state(db: Option<Db>, pairs: &[(&str, &str)]) -> AppState {
    let pairs: HashMap<&str, &str> = pairs.iter().copied().collect();
    let lookup = |name: &str| pairs.get(name).map(|v| v.to_string());
    let settings = Settings::from_lookup(&lookup).unwrap();
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    AppState::new(identity, settings, db)
}

pub fn app_with(db: &Db, pairs: &[(&str, &str)]) -> Router {
    build_router(state(Some(db.clone()), pairs))
}

pub fn app(db: &Db) -> Router {
    app_with(db, &[])
}

pub struct Reply {
    pub status: u16,
    pub set_cookies: Vec<String>,
    pub body: Value,
    pub text: String,
}

impl Reply {
    pub fn cookie(&self, name: &str) -> String {
        let prefix = format!("{name}=");
        let found = self.set_cookies.iter().find(|c| c.starts_with(&prefix));
        let rest = found.unwrap().get(prefix.len()..).unwrap();
        rest.split(';').next().unwrap().to_string()
    }

    pub fn session(&self) -> String {
        format!("session={}", self.cookie("session"))
    }

    pub fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.text);
        assert_eq!(self.body["error"]["code"], code, "{}", self.text);
    }

    pub fn message(&self) -> &Value {
        &self.body["error"]["message"]
    }

    pub fn assert_issued(&self, prefix: &str, tail: &str) {
        let session = self.cookie(&format!("{prefix}session"));
        let csrf = self.cookie(&format!("{prefix}csrf"));
        assert_eq!((session.len(), csrf.len()), (43, 43));
        assert_ne!(session, csrf);
        let expected = [
            format!("{prefix}session={session}; HttpOnly; {ATTRS}{tail}"),
            format!("{prefix}csrf={csrf}; {ATTRS}{tail}"),
        ];
        assert_eq!(self.set_cookies, expected);
        assert_eq!(self.body["csrf_token"], csrf);
    }

    pub fn user(&self) -> UserId {
        let id = self.body["account"]["user"]["id"].as_str().unwrap();
        UserId::from_uuid(Uuid::parse_str(id).unwrap())
    }

    pub fn org(&self) -> TenantId {
        let id = self.body["active_organization_id"].as_str().unwrap();
        TenantId::from_uuid(Uuid::parse_str(id).unwrap())
    }
}

pub fn request(method: &str, uri: &str, cookie: &str, csrf: &str, body: Value) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(uri);
    if !cookie.is_empty() {
        builder = builder.header(header::COOKIE, cookie);
    }
    if !csrf.is_empty() {
        builder = builder.header("x-csrf-token", csrf);
    }
    if body.is_null() {
        return builder.body(Body::empty()).unwrap();
    }
    let builder = builder.header(header::CONTENT_TYPE, "application/json");
    builder.body(Body::from(body.to_string())).unwrap()
}

pub async fn send(app: &Router, request: Request<Body>) -> Reply {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let set_cookies = response.headers().get_all(header::SET_COOKIE).iter();
    let set_cookies = set_cookies
        .map(|v| v.to_str().unwrap().to_string())
        .collect();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    Reply {
        status,
        set_cookies,
        body,
        text,
    }
}

pub async fn go(
    app: &Router,
    method: &str,
    uri: &str,
    cookie: &str,
    csrf: &str,
    body: Value,
) -> Reply {
    send(app, request(method, uri, cookie, csrf, body)).await
}

pub fn signup_body(email: &str) -> Value {
    json!({
        "email": email,
        "password": PASSWORD,
        "display_name": "Ann",
        "organization_name": "Acme",
    })
}

pub async fn register(app: &Router, email: &str) -> Reply {
    go(app, "POST", REGISTER, "", "", signup_body(email)).await
}

pub async fn login(app: &Router, email: &str, password: &str, cookie: &str) -> Reply {
    let body = json!({ "email": email, "password": password });
    go(app, "POST", LOGIN, cookie, "", body).await
}

pub async fn get_session(app: &Router, cookie: &str) -> Reply {
    go(app, "GET", SESSION, cookie, "", NO).await
}

pub async fn status_of(app: &Router, cookie: &str) -> u16 {
    get_session(app, cookie).await.status
}

pub async fn insert_org(db: &Db, slug: &str) -> TenantId {
    let mut tx = db.system_tx().await.unwrap();
    let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
    let query = sqlx::query_scalar(sql).bind(slug);
    let id: Uuid = query.fetch_one(tx.conn()).await.unwrap();
    tx.commit().await.unwrap();
    TenantId::from_uuid(id)
}

pub async fn add_member(db: &Db, org: TenantId, user: UserId, role: &str, age_days: i32) {
    let mut tx = db.system_tx().await.unwrap();
    let sql = format!(
        "INSERT INTO memberships (organization_id, user_id, role, created_at) \
         VALUES ('{org}', '{user}', '{role}', now() - interval '{age_days} days')"
    );
    sqlx::query(&sql).execute(tx.conn()).await.unwrap();
    tx.commit().await.unwrap();
}

pub async fn attempts(db: &Db, ip: &str) -> i64 {
    let sql = "SELECT count(*) FROM login_attempts WHERE key_hash = $1";
    let query = sqlx::query_scalar(sql).bind(auth::throttle::ip_key(ip.parse().unwrap()).to_vec());
    query.fetch_one(db.pool()).await.unwrap()
}
