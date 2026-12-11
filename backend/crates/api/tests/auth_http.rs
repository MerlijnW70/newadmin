#![cfg(test)]

use std::collections::HashMap;

use api::session::{CurrentTenant, CurrentUser};
use api::{AppState, apply_layers, build_router};
use auth::Token;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderValue, Request, header};
use axum::routing::get;
use axum::{Json, Router};
use config::{AppIdentity, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use kernel::{TenantId, UserId};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";
const WRONG: &str = "wrong password!";
const ATTRS: &str = "SameSite=Lax; Path=/; Max-Age=2592000";
const REGISTER: &str = "/api/v1/auth/register";
const LOGIN: &str = "/api/v1/auth/login";
const LOGOUT: &str = "/api/v1/auth/logout";
const SESSION: &str = "/api/v1/auth/session";
const SWITCH: &str = "/api/v1/auth/switch-organization";
const NO: Value = Value::Null;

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

fn app_with(db: &Db, pairs: &[(&str, &str)]) -> Router {
    build_router(state(Some(db.clone()), pairs))
}

fn app(db: &Db) -> Router {
    app_with(db, &[])
}

struct Reply {
    status: u16,
    set_cookies: Vec<String>,
    body: Value,
    text: String,
}

impl Reply {
    fn cookie(&self, name: &str) -> String {
        let prefix = format!("{name}=");
        let found = self.set_cookies.iter().find(|c| c.starts_with(&prefix));
        let rest = &found.unwrap()[prefix.len()..];
        rest.split(';').next().unwrap().to_string()
    }

    fn session(&self) -> String {
        format!("session={}", self.cookie("session"))
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.text);
        assert_eq!(self.body["error"]["code"], code, "{}", self.text);
    }

    fn message(&self) -> &Value {
        &self.body["error"]["message"]
    }

    fn assert_issued(&self, prefix: &str, tail: &str) {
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

    fn user(&self) -> UserId {
        let id = self.body["account"]["user"]["id"].as_str().unwrap();
        UserId::from_uuid(Uuid::parse_str(id).unwrap())
    }

    fn org(&self) -> TenantId {
        let id = self.body["active_organization_id"].as_str().unwrap();
        TenantId::from_uuid(Uuid::parse_str(id).unwrap())
    }
}

fn request(method: &str, uri: &str, cookie: &str, csrf: &str, body: Value) -> Request<Body> {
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

async fn send(app: &Router, request: Request<Body>) -> Reply {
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

async fn go(app: &Router, method: &str, uri: &str, cookie: &str, csrf: &str, body: Value) -> Reply {
    send(app, request(method, uri, cookie, csrf, body)).await
}

fn signup_body(email: &str) -> Value {
    json!({
        "email": email,
        "password": PASSWORD,
        "display_name": "Ann",
        "organization_name": "Acme",
    })
}

async fn register(app: &Router, email: &str) -> Reply {
    go(app, "POST", REGISTER, "", "", signup_body(email)).await
}

async fn login(app: &Router, email: &str, password: &str, cookie: &str) -> Reply {
    let body = json!({ "email": email, "password": password });
    go(app, "POST", LOGIN, cookie, "", body).await
}

async fn get_session(app: &Router, cookie: &str) -> Reply {
    go(app, "GET", SESSION, cookie, "", NO).await
}

async fn status_of(app: &Router, cookie: &str) -> u16 {
    get_session(app, cookie).await.status
}

async fn insert_org(db: &Db, slug: &str) -> TenantId {
    let mut tx = db.system_tx().await.unwrap();
    let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
    let query = sqlx::query_scalar(sql).bind(slug);
    let id: Uuid = query.fetch_one(tx.conn()).await.unwrap();
    tx.commit().await.unwrap();
    TenantId::from_uuid(id)
}

async fn add_member(db: &Db, org: TenantId, user: UserId, role: &str, age_days: i32) {
    let mut tx = db.system_tx().await.unwrap();
    let sql = format!(
        "INSERT INTO memberships (organization_id, user_id, role, created_at) \
         VALUES ('{org}', '{user}', '{role}', now() - interval '{age_days} days')"
    );
    sqlx::query(&sql).execute(tx.conn()).await.unwrap();
    tx.commit().await.unwrap();
}

async fn attempts(db: &Db, ip: &str) -> i64 {
    let sql = "SELECT count(*) FROM login_attempts WHERE key_hash = $1";
    let query = sqlx::query_scalar(sql).bind(auth::throttle::ip_key(ip.parse().unwrap()).to_vec());
    query.fetch_one(db.pool()).await.unwrap()
}

#[tokio::test]
async fn e1_register_sets_dev_cookies_and_returns_the_account() {
    let test_db = TestDb::create().await.unwrap();
    let reply = register(&app(test_db.db()), " Ann@Example.com ").await;
    assert_eq!(reply.status, 201, "{}", reply.text);
    reply.assert_issued("", "");
    let org = reply.body["active_organization_id"].clone();
    let user = reply.body["account"]["user"]["id"].clone();
    let account = json!({
        "user": { "id": user, "email": "ann@example.com", "display_name": "Ann", "locale": "nl" },
        "organizations": [{ "id": org, "name": "Acme", "slug": "acme", "role": "owner",
            "default_locale": "nl" }],
    });
    let csrf = reply.cookie("csrf");
    let expected = json!({ "account": account, "active_organization_id": org, "csrf_token": csrf, "password_change_required": false });
    assert_eq!(reply.body, expected);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_production_uses_host_prefixed_secure_cookies() {
    let test_db = TestDb::create().await.unwrap();
    let pairs = [("APP_ENV", "production"), ("APP_ALLOW_SIGNUP", "true")];
    let prod = app_with(test_db.db(), &pairs);
    let reply = register(&prod, "ann@example.com").await;
    assert_eq!(reply.status, 201, "{}", reply.text);
    reply.assert_issued("__Host-", "; Secure");
    let session = reply.cookie("__Host-session");
    assert_eq!(status_of(&prod, &format!("session={session}")).await, 401);
    let cookie = format!("__Host-session={session}");
    assert_eq!(status_of(&prod, &cookie).await, 200);
    let csrf = reply.cookie("__Host-csrf");
    let out = go(&prod, "POST", LOGOUT, &cookie, &csrf, NO).await;
    assert_eq!(out.status, 204);
    let cleared = [
        "__Host-session=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0; Secure",
        "__Host-csrf=; SameSite=Lax; Path=/; Max-Age=0; Secure",
    ];
    assert_eq!(out.set_cookies, cleared);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e3_session_needs_a_valid_cookie() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let reply = register(&app, "ann@example.com").await;
    let current = get_session(&app, &reply.session()).await;
    assert_eq!(current.status, 200);
    let account = &reply.body["account"];
    let org = &reply.body["active_organization_id"];
    let expected = json!({ "account": account, "active_organization_id": org, "password_change_required": false });
    assert_eq!(current.body, expected);
    let unknown = format!("session={}", Token::generate().encode());
    let renamed = reply.session().replace("session=", "other=");
    for cookie in ["", "session=garbage", &unknown, &renamed] {
        get_session(&app, cookie).await.fails(401, "unauthorized");
    }
    let without_db = build_router(state(None, &[]));
    let reply = get_session(&without_db, &reply.session()).await;
    reply.fails(401, "unauthorized");
    assert_eq!(reply.message(), "Authentication required");
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e4_logout_requires_csrf_then_clears_cookies() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let reply = register(&app, "ann@example.com").await;
    let other = register(&app, "bob@example.com").await;
    let (cookie, csrf) = (reply.session(), reply.cookie("csrf"));
    for token in ["", &other.cookie("csrf"), "garbage"] {
        let denied = go(&app, "POST", LOGOUT, &cookie, token, NO).await;
        denied.fails(403, "csrf_failed");
        assert_eq!(denied.message(), "Access denied");
    }
    let delete = go(&app, "DELETE", LOGOUT, &cookie, "", NO).await;
    delete.fails(403, "csrf_failed");
    let options = go(&app, "OPTIONS", LOGOUT, &cookie, "", NO).await;
    assert_eq!(options.status, 405);
    let head = go(&app, "HEAD", SESSION, &cookie, "", NO).await;
    assert_eq!(head.status, 200);
    let garbage = go(&app, "POST", LOGOUT, "session=garbage", &csrf, NO).await;
    garbage.fails(403, "csrf_failed");
    assert_eq!(status_of(&app, &cookie).await, 200);
    let anonymous = go(&app, "POST", LOGOUT, "", "", NO).await;
    anonymous.fails(401, "unauthorized");
    let out = go(&app, "POST", LOGOUT, &cookie, &csrf, NO).await;
    assert_eq!((out.status, out.text.as_str()), (204, ""));
    let cleared = [
        "session=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0",
        "csrf=; SameSite=Lax; Path=/; Max-Age=0",
    ];
    assert_eq!(out.set_cookies, cleared);
    assert_eq!(status_of(&app, &cookie).await, 401);
    assert_eq!(status_of(&app, &other.session()).await, 200);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e5_login_failures_are_throttled() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    register(&app, "ann@example.com").await;
    let signed_up = register(&app, "bob@example.com").await;
    for _ in 0..5 {
        let failed = login(&app, "ann@example.com", WRONG, "").await;
        failed.fails(401, "unauthorized");
        assert!(failed.set_cookies.is_empty());
    }
    let blocked = login(&app, "ann@example.com", PASSWORD, "").await;
    blocked.fails(429, "rate_limited");
    login(&app, "bob@example.com", WRONG, "")
        .await
        .fails(401, "unauthorized");
    let mut reply = login(&app, "bob@example.com", PASSWORD, "").await;
    assert_eq!(reply.status, 200, "{}", reply.text);
    assert!(reply.set_cookies.pop().unwrap().starts_with("device="));
    reply.assert_issued("", "");
    let account = &signed_up.body["account"];
    let org = &signed_up.body["active_organization_id"];
    let csrf = reply.cookie("csrf");
    let expected = json!({ "account": account, "active_organization_id": org, "csrf_token": csrf, "password_change_required": false });
    assert_eq!(reply.body, expected);
    assert_eq!(status_of(&app, &reply.session()).await, 200);
    assert_eq!(status_of(&app, &signed_up.session()).await, 200);
    let again = login(&app, "bob@example.com", PASSWORD, &reply.session()).await;
    assert_eq!(again.status, 200);
    assert_eq!(status_of(&app, &reply.session()).await, 401);
    assert_eq!(status_of(&app, &again.session()).await, 200);
    let stale = login(&app, "bob@example.com", PASSWORD, "session=garbage").await;
    assert_eq!(stale.status, 200);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn login_records_the_peer_ip_or_unspecified() {
    let test_db = TestDb::create().await.unwrap();
    let (db, app) = (test_db.db(), app(test_db.db()));
    let body = json!({ "email": "x@example.com", "password": WRONG });
    let mut peer = request("POST", LOGIN, "", "", body);
    let addr = std::net::SocketAddr::from(([192, 0, 2, 10], 5000));
    peer.extensions_mut().insert(ConnectInfo(addr));
    assert_eq!(send(&app, peer).await.status, 401);
    assert_eq!(attempts(db, "192.0.2.10").await, 1);
    assert_eq!(attempts(db, "0.0.0.0").await, 0);
    login(&app, "x@example.com", WRONG, "").await;
    assert_eq!(attempts(db, "192.0.2.10").await, 1);
    assert_eq!(attempts(db, "0.0.0.0").await, 1);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn register_revokes_a_session_it_carries() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let first = register(&app, "ann@example.com").await;
    let body = signup_body("bob@example.com");
    let second = go(&app, "POST", REGISTER, &first.session(), "", body).await;
    assert_eq!(second.status, 201, "{}", second.text);
    assert_eq!(status_of(&app, &first.session()).await, 401);
    assert_eq!(status_of(&app, &second.session()).await, 200);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e6_register_can_be_disabled_and_validates() {
    let test_db = TestDb::create().await.unwrap();
    let closed = app_with(test_db.db(), &[("APP_ALLOW_SIGNUP", "false")]);
    let reply = register(&closed, "ann@example.com").await;
    reply.fails(403, "signup_disabled");
    assert_eq!(reply.message(), "Access denied");
    assert!(reply.set_cookies.is_empty());
    let mut body = signup_body("nope");
    body["password"] = json!("short");
    let reply = go(&app(test_db.db()), "POST", REGISTER, "", "", body).await;
    reply.fails(422, "validation_failed");
    let fields = reply.body["error"]["fields"].as_array().unwrap().iter();
    let fields: Vec<&Value> = fields.map(|field| &field["field"]).collect();
    assert_eq!(fields, [&json!("email"), &json!("password")]);
    let query = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM users");
    assert_eq!(query.fetch_one(test_db.db().pool()).await.unwrap(), 0);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e7_non_json_bodies_are_415() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    for uri in [REGISTER, LOGIN] {
        let mut plain = request("POST", uri, "", "", signup_body("ann@example.com"));
        let text = HeaderValue::from_static("text/plain");
        plain.headers_mut().insert(header::CONTENT_TYPE, text);
        let reply = send(&app, plain).await;
        reply.fails(415, "unsupported_media_type");
        assert_eq!(reply.message(), "Unsupported media type");
    }
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e8_switch_organization_rotates_the_session() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let reply = register(&app, "ann@example.com").await;
    let (cookie, csrf, first) = (reply.session(), reply.cookie("csrf"), reply.org());
    let stranger = insert_org(db, "stranger").await;
    let body = |org: TenantId| json!({ "organization_id": org });
    let denied = go(&app, "POST", SWITCH, &cookie, "", body(stranger)).await;
    denied.fails(403, "csrf_failed");
    let denied = go(&app, "POST", SWITCH, &cookie, &csrf, body(stranger)).await;
    denied.fails(403, "forbidden");
    assert_eq!(get_session(&app, &cookie).await.org(), first);
    let second = insert_org(db, "second").await;
    add_member(db, second, reply.user(), "admin", 1).await;
    let switched = go(&app, "POST", SWITCH, &cookie, &csrf, body(second)).await;
    assert_eq!(switched.status, 200, "{}", switched.text);
    switched.assert_issued("", "");
    assert_ne!(switched.session(), cookie);
    assert_ne!(switched.cookie("csrf"), csrf);
    assert_eq!(switched.org(), second);
    let organizations = &switched.body["account"]["organizations"];
    let admin = json!({ "id": second, "name": "second", "slug": "second", "role": "admin",
        "default_locale": "nl" });
    assert_eq!(organizations[0], admin);
    assert_eq!(organizations[1]["id"], json!(first));
    assert_eq!(organizations.as_array().unwrap().len(), 2);
    get_session(&app, &cookie).await.fails(401, "unauthorized");
    let current = get_session(&app, &switched.session()).await;
    assert_eq!(current.status, 200);
    assert_eq!(current.org(), second);
    assert_eq!(current.body["account"], switched.body["account"]);
    test_db.drop_db().await.unwrap();
}

async fn tenant_route(t: CurrentTenant) -> Json<Value> {
    Json(json!({ "user_id": t.user_id, "tenant": t.tenant, "role": t.role.as_str() }))
}

async fn user_route(user: CurrentUser) -> Json<Value> {
    Json(json!({ "user_id": user.user_id, "session_user": user.session.info.user_id }))
}

#[tokio::test]
async fn e9_current_tenant_requires_an_active_membership() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let reply = register(&app(db), "ann@example.com").await;
    let (user, org, state) = (reply.user(), reply.org(), state(Some(db.clone()), &[]));
    let ctx = auth::EventContext::new([192, 0, 2, 9].into(), None, false);
    let routes = Router::new()
        .route("/tenant", get(tenant_route))
        .route("/user", get(user_route))
        .with_state(state.clone());
    let routes = apply_layers(routes, &state);
    let fetch = async |uri: &str, active: Option<TenantId>| {
        let session = auth::create_session(db, user, active, &ctx, None).await;
        let cookie = format!("session={}", session.unwrap().token.encode());
        go(&routes, "GET", uri, &cookie, "", NO).await
    };
    let none = fetch("/tenant", None).await;
    none.fails(403, "no_active_organization");
    assert_eq!(none.message(), "Access denied");
    let users = fetch("/user", None).await;
    assert_eq!(users.body, json!({ "user_id": user, "session_user": user }));
    for uri in ["/user", "/tenant"] {
        let anonymous = go(&routes, "GET", uri, "", "", NO).await;
        anonymous.fails(401, "unauthorized");
    }
    let stranger = insert_org(db, "stranger").await;
    fetch("/tenant", Some(stranger))
        .await
        .fails(403, "forbidden");
    let owned = fetch("/tenant", Some(org)).await;
    assert_eq!(owned.status, 200);
    let expected = json!({ "user_id": user, "tenant": org, "role": "owner" });
    assert_eq!(owned.body, expected);
    add_member(db, stranger, user, "bookkeeper", 0).await;
    let member = fetch("/tenant", Some(stranger)).await;
    let expected = json!({ "user_id": user, "tenant": stranger, "role": "bookkeeper" });
    assert_eq!(member.body, expected);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e10_bodies_never_contain_session_tokens() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let registered = register(&app, "ann@example.com").await;
    let logged_in = login(&app, "ann@example.com", PASSWORD, "").await;
    let second = insert_org(db, "second").await;
    add_member(db, second, registered.user(), "member", 0).await;
    let (cookie, csrf) = (logged_in.session(), logged_in.cookie("csrf"));
    let current = get_session(&app, &cookie).await;
    let body = json!({ "organization_id": second });
    let switched = go(&app, "POST", SWITCH, &cookie, &csrf, body).await;
    assert_eq!(switched.status, 200);
    let (cookie, csrf) = (switched.session(), switched.cookie("csrf"));
    let out = go(&app, "POST", LOGOUT, &cookie, &csrf, NO).await;
    assert_eq!(out.status, 204);
    let tokens = [&registered, &logged_in, &switched].map(|reply| reply.cookie("session"));
    for reply in [&registered, &logged_in, &current, &switched, &out] {
        for token in &tokens {
            assert!(!reply.text.contains(token.as_str()), "{}", reply.text);
        }
    }
    test_db.drop_db().await.unwrap();
}
