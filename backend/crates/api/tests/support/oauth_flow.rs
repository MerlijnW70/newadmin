use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request};
use config::{AppIdentity, Settings, WebauthnSettings};
use db::Db;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::net::SocketAddr;
use tower::ServiceExt;

pub const ORIGIN: &str = "https://app.example.com";
pub const CB: &str = "https://client.example.com/cb";
pub const CB_FORM: &str = "https%3A%2F%2Fclient.example.com%2Fcb";

pub const CHALLENGE: &str = "eU7O5rW4UKOqHRXyzCQ7jH9VrDiq-4cy0kaqrdwPwH8";
pub const FORM: &str = "application/x-www-form-urlencoded";
pub const JSON: &str = "application/json";
pub const PEER: &str = "198.51.100.7:4000";
pub const READ: &str = "tools%3Aread";

pub struct Reply {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Value,
}

impl Reply {
    pub fn is(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.body);
        &self.body
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(|value| value.to_str().unwrap())
    }

    pub fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.is(status)["error"]["code"], code);
    }

    pub fn oauth(&self, status: u16, error: &str) {
        assert_eq!(self.is(status)["error"], error);
        assert_eq!(self.header("cache-control"), Some("no-store"));
    }

    pub fn text(&self, name: &str) -> String {
        self.body[name].as_str().unwrap().to_string()
    }
}

pub struct User {
    pub cookie: String,
    pub csrf: String,
    pub org: String,
}

pub type Headers<'a> = &'a [(&'a str, &'a str)];

pub fn app(db: &Db, oauth: bool) -> Router {
    let origin = oauth.then(|| ORIGIN.to_string());
    let lookup = move |name: &str| origin.clone().filter(|_| name == "APP_PUBLIC_ORIGIN");
    let mut settings = Settings::from_lookup(&lookup).unwrap();
    settings.webauthn = WebauthnSettings::from_lookup(&lookup, "Test App").unwrap();
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    build_router(AppState::new(identity, settings, Some(db.clone())))
}

pub async fn send_at(
    app: &Router,
    peer: &str,
    call: (&str, &str),
    headers: Headers<'_>,
    body: &str,
) -> Reply {
    let mut builder = Request::builder().method(call.0).uri(call.1);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let mut request = builder.body(Body::from(body.to_string())).unwrap();
    let peer: SocketAddr = peer.parse().unwrap();
    request.extensions_mut().insert(ConnectInfo(peer));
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

pub async fn send(app: &Router, call: (&str, &str), headers: Headers<'_>, body: &str) -> Reply {
    send_at(app, PEER, call, headers, body).await
}

pub async fn get(app: &Router, uri: &str) -> Reply {
    send(app, ("GET", uri), &[], "").await
}

pub async fn post(app: &Router, uri: &str, content_type: &str, body: &str) -> Reply {
    send(app, ("POST", uri), &[("content-type", content_type)], body).await
}

pub async fn signup(app: &Router, email: &str) -> User {
    let body = json!({
        "email": email,
        "password": "correct horse battery",
        "display_name": "Ann",
        "organization_name": "Fictional",
    });
    let reply = post(app, "/api/v1/auth/register", JSON, &body.to_string()).await;
    let cookies = reply.headers.get_all("set-cookie").iter();
    let mut cookies = cookies.map(|value| value.to_str().unwrap());
    let session = cookies.find(|c| c.starts_with("session=")).unwrap();
    User {
        cookie: session.split(';').next().unwrap().to_string(),
        csrf: reply.text("csrf_token"),
        org: reply.text("active_organization_id"),
    }
}

pub async fn as_user(app: &Router, user: &User, call: (&str, &str), body: Value) -> Reply {
    let headers = [
        ("cookie", user.cookie.as_str()),
        ("x-csrf-token", user.csrf.as_str()),
        ("content-type", JSON),
    ];
    send(app, call, &headers, &body.to_string()).await
}

pub async fn view(app: &Router, user: &User, id: &str) -> Reply {
    let uri = format!("/api/v1/oauth/requests/{id}");
    as_user(app, user, ("GET", &uri), Value::Null).await
}

pub async fn decide(app: &Router, user: &User, id: &str, body: Value) -> Reply {
    let uri = format!("/api/v1/oauth/requests/{id}/decision");
    as_user(app, user, ("POST", &uri), body).await
}

pub async fn client(app: &Router) -> String {
    let body = json!({ "client_name": "Fictional Desktop", "redirect_uris": [CB] });
    let reply = post(app, "/oauth/register", JSON, &body.to_string()).await;
    reply.is(201);
    reply.text("client_id")
}

pub fn authorize_uri(client_id: &str, redirect: &str, scope: &str) -> String {
    let resource = "https%3A%2F%2Fapp.example.com%2Fmcp";
    format!(
        "/oauth/authorize?client_id={client_id}&redirect_uri={redirect}&response_type=code\
         &code_challenge={CHALLENGE}&code_challenge_method=S256&scope={scope}\
         &resource={resource}&state=st-1"
    )
}

pub async fn request_id(app: &Router, client_id: &str, scope: &str) -> String {
    let reply = get(app, &authorize_uri(client_id, CB_FORM, scope)).await;
    assert_eq!(reply.status, 302);
    let prefix = format!("{ORIGIN}/oauth/consent?request=");
    let id = reply.header("location").unwrap().strip_prefix(&prefix);
    id.unwrap().to_string()
}

pub fn code_of(redirect_to: &str) -> String {
    let rest = redirect_to.strip_prefix(&format!("{CB}?code=")).unwrap();
    let (code, tail) = rest.split_once('&').unwrap();
    assert_eq!(tail, "state=st-1&iss=https%3A%2F%2Fapp.example.com");
    code.to_string()
}

pub async fn approve(app: &Router, user: &User, id: &str, org: &str) -> String {
    let body = json!({ "approve": true, "organization_id": org });
    let reply = decide(app, user, id, body).await;
    reply.is(200);
    code_of(&reply.text("redirect_to"))
}

pub async fn token(app: &Router, form: &str) -> Reply {
    post(app, "/oauth/token", FORM, form).await
}

pub async fn mcp(app: &Router, access: &str, method: &str) -> Reply {
    let bearer = format!("Bearer {access}");
    let mut headers = vec![("content-type", JSON), ("accept", JSON)];
    if !access.is_empty() {
        headers.push(("authorization", bearer.as_str()));
    }
    let params = json!({ "protocolVersion": "2025-11-25", "capabilities": {} });
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    send(app, ("POST", "/mcp"), &headers, &body.to_string()).await
}

pub async fn sql(db: &Db, statement: &str) {
    sqlx::query(statement).execute(db.pool()).await.unwrap();
}
