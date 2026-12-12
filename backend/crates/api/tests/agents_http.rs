#![cfg(test)]

use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock};

use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, header};
use config::{AppIdentity, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use tracing_subscriber::fmt::MakeWriter;

const PASSWORD: &str = "correct horse battery";
const GRANTS: &str = "/api/v1/agents/grants";
const WHOAMI: &str = "/api/v1/agent/whoami";
const TOOLS: &str = "/api/v1/agent/tools";
const SESSION: &str = "/api/v1/auth/session";
const MEMBERS: &str = "/api/v1/members";
const INVITATIONS: &str = "/api/v1/members/invitations";
const ACCEPT: &str = "/api/v1/invitations/accept";
const SWITCH: &str = "/api/v1/auth/switch-organization";
const REAUTH: &str = "/api/v1/account/reauth";
const CHALLENGE: &str = "Bearer error=\"invalid_token\"";
const NO: Value = Value::Null;
const READONLY_TOOLS: [&str; 12] = [
    "clients.list",
    "clients.get",
    "documents.list",
    "documents.get",
    "payments.list",
    "receivables.list",
    "peppol.transmissions",
    "inbox.list",
    "inbox.get",
    "mail.messages",
    "reminders.list",
    "documents.price_history",
];

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl io::Write for Logs {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Logs {
    type Writer = Logs;

    fn make_writer(&'a self) -> Logs {
        self.clone()
    }
}

static LOGS: OnceLock<Logs> = OnceLock::new();

fn logs() -> &'static Logs {
    LOGS.get_or_init(|| {
        let logs = Logs::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(logs.clone())
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).unwrap();
        logs
    })
}

fn app(db: &Db) -> Router {
    let settings = Settings::from_lookup(&|_| None).unwrap();
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    build_router(AppState::new(identity, settings, Some(db.clone())))
}

struct Reply {
    status: u16,
    challenge: Option<String>,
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

    fn is(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.text);
        &self.body
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "{}", self.text);
        assert_eq!(self.body["error"]["code"], code, "{}", self.text);
    }

    fn refused_bearer(&self) {
        self.fails(401, "agent_token_invalid");
        assert_eq!(self.challenge.as_deref(), Some(CHALLENGE));
        let request_id = self.body["error"]["request_id"].as_str().unwrap();
        assert!(!request_id.is_empty());
    }
}

#[derive(Default)]
struct Call<'a> {
    method: &'a str,
    uri: &'a str,
    session: &'a str,
    csrf: &'a str,
    bearer: &'a str,
    key: &'a str,
    body: Value,
}

async fn send(app: &Router, call: Call<'_>) -> Reply {
    let mut builder = Request::builder().method(call.method).uri(call.uri);
    if !call.session.is_empty() {
        builder = builder.header(header::COOKIE, format!("session={}", call.session));
    }
    if !call.csrf.is_empty() {
        builder = builder.header("x-csrf-token", call.csrf);
    }
    if !call.bearer.is_empty() {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {}", call.bearer));
    }
    if !call.key.is_empty() {
        builder = builder.header("idempotency-key", call.key);
    }
    let body = if call.body.is_null() {
        Body::empty()
    } else {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(call.body.to_string())
    };
    let mut request = builder.body(body).unwrap();
    let peer: SocketAddr = "198.51.100.23:5000".parse().unwrap();
    request.extensions_mut().insert(ConnectInfo(peer));
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let challenge = response
        .headers()
        .get(header::WWW_AUTHENTICATE)
        .map(|value| value.to_str().unwrap().to_string());
    let set_cookies = response.headers().get_all(header::SET_COOKIE).iter();
    let set_cookies = set_cookies
        .map(|value| value.to_str().unwrap().to_string())
        .collect();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    Reply {
        status,
        challenge,
        set_cookies,
        body,
        text,
    }
}

async fn bearer(app: &Router, uri: &str, token: &str) -> Reply {
    let call = Call {
        method: "GET",
        uri,
        bearer: token,
        ..Call::default()
    };
    send(app, call).await
}

#[derive(Clone)]
struct Client {
    app: Router,
    db: Db,
    session: String,
    csrf: String,
    user: String,
    org: Value,
}

impl Client {
    fn signed_in_by(&self, reply: &Reply) -> Client {
        assert!(reply.status < 300, "{}", reply.text);
        Client {
            session: reply.cookie("session"),
            csrf: reply.cookie("csrf"),
            org: reply.body["active_organization_id"].clone(),
            ..self.clone()
        }
    }

    async fn register(app: &Router, db: &Db, email: &str) -> Client {
        let body = json!({ "email": email, "password": PASSWORD,
            "display_name": "Kim Fictional", "organization_name": "Fictional Works" });
        let call = Call {
            method: "POST",
            uri: "/api/v1/auth/register",
            body,
            ..Call::default()
        };
        let reply = send(app, call).await;
        let user = reply.is(201)["account"]["user"]["id"]
            .as_str()
            .unwrap()
            .into();
        let blank = Client {
            app: app.clone(),
            db: db.clone(),
            session: String::new(),
            csrf: String::new(),
            user,
            org: Value::Null,
        };
        blank.signed_in_by(&reply)
    }

    async fn go(&self, method: &str, uri: &str, body: Value) -> Reply {
        let call = Call {
            method,
            uri,
            session: &self.session,
            csrf: &self.csrf,
            body,
            ..Call::default()
        };
        send(&self.app, call).await
    }

    async fn join(&self, email: &str, role: &str) -> Client {
        let invite = json!({ "email": email, "role": role });
        let invited = self.go("POST", INVITATIONS, invite).await;
        let token = invited.is(201)["token"].clone();
        let user = Client::register(&self.app, &self.db, email).await;
        let accepted = user.go("POST", ACCEPT, json!({ "token": token })).await;
        accepted.is(200);
        let reply = user
            .go("POST", SWITCH, json!({ "organization_id": self.org }))
            .await;
        user.signed_in_by(&reply)
    }

    async fn grant(&self, scopes: &[&str]) -> (Value, String) {
        let body = json!({ "name": "Fictional agent", "scopes": scopes, "expires_in_days": 30 });
        let reply = self.go("POST", GRANTS, body).await;
        let created = reply.is(201);
        let token = created["token"].as_str().unwrap().to_string();
        (created["grant"].clone(), token)
    }
}

fn tool_names(reply: &Reply) -> Vec<String> {
    let tools = reply.is(200)["tools"].as_array().unwrap();
    tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect()
}

async fn start() -> (TestDb, Router, Client) {
    logs();
    let test = TestDb::create().await.unwrap();
    let app = app(test.db());
    let ann = Client::register(&app, test.db(), "ann@example.com").await;
    (test, app, ann)
}

async fn dump(db: &Db, table: &str) -> String {
    let sql = format!("SELECT coalesce(string_agg(to_jsonb(t)::text, '\n'), '') FROM {table} t");
    sqlx::query_scalar(&sql).fetch_one(db.pool()).await.unwrap()
}

#[tokio::test]
async fn the_full_flow_shows_the_token_once_and_revocation_ends_it_e3_e4() {
    let logs = logs();
    let (test, app, ann) = start().await;
    let reauth = json!({ "password": PASSWORD });
    ann.go("POST", REAUTH, reauth).await.is(204);
    let body = json!({ "name": "Fictional agent", "scopes": ["tools:read"],
        "tool_allowlist": ["clients.list", "documents.get"], "expires_in_days": 14 });
    let created = ann.go("POST", GRANTS, body).await;
    let grant = created.is(201)["grant"].clone();
    let token = created.body["token"].as_str().unwrap().to_string();
    assert_eq!(token.len(), 47);
    assert!(token.starts_with("agt_"));
    assert_eq!(grant["kind"], "personal");
    assert_eq!(grant["scopes"], json!(["tools:read"]));
    assert_eq!(
        grant["tool_allowlist"],
        json!(["clients.list", "documents.get"])
    );
    assert_eq!(grant["user_id"], json!(ann.user));
    let listed = ann.go("GET", GRANTS, NO).await;
    assert_eq!(listed.is(200)["grants"], json!([grant]));
    let whoami = bearer(&app, WHOAMI, &token).await;
    let expected = json!({ "grant_id": grant["id"], "name": "Fictional agent",
        "organization_id": ann.org, "scopes": ["tools:read"], "role": "owner",
        "expires_at": grant["expires_at"] });
    assert_eq!(whoami.is(200), &expected);
    let tools = bearer(&app, TOOLS, &token).await;
    assert_eq!(tool_names(&tools), ["clients.list", "documents.get"]);
    let first = &tools.body["tools"][0];
    assert_eq!(first["effect"], "read");
    assert!(first["input_schema"].is_object());
    assert_eq!(first.as_object().unwrap().len(), 3);
    let after_use = ann.go("GET", GRANTS, NO).await;
    assert!(after_use.is(200)["grants"][0]["last_used_at"].is_string());
    let uri = format!("{GRANTS}/{}", grant["id"].as_str().unwrap());
    assert_eq!(ann.go("DELETE", &uri, NO).await.status, 204);
    bearer(&app, WHOAMI, &token).await.refused_bearer();
    bearer(&app, TOOLS, &token).await.refused_bearer();
    let revoked = ann.go("GET", GRANTS, NO).await;
    assert!(revoked.is(200)["grants"][0]["revoked_at"].is_string());
    for text in [
        &listed.text,
        &whoami.text,
        &tools.text,
        &after_use.text,
        &revoked.text,
    ] {
        assert!(!text.contains("agt_"), "{text}");
    }
    let secret = &token[4..];
    for table in ["audit_log", "auth_events"] {
        let rows = dump(test.db(), table).await;
        assert!(!rows.is_empty(), "{table}");
        assert!(!rows.contains("agt_") && !rows.contains(secret), "{table}");
    }
    let captured = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert!(captured.contains("request completed"));
    assert!(captured.contains("/api/v1/agent/whoami"));
    assert!(!captured.contains("agt_") && !captured.contains(secret));
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn bearer_tokens_and_cookies_never_stand_in_for_each_other() {
    let (test, app, ann) = start().await;
    let (_, token) = ann.grant(&["tools:read"]).await;
    for uri in [GRANTS, SESSION, MEMBERS] {
        bearer(&app, uri, &token).await.fails(401, "unauthorized");
    }
    let call = Call {
        method: "POST",
        uri: GRANTS,
        bearer: &token,
        body: json!({ "name": "x", "scopes": ["tools:read"], "expires_in_days": 1 }),
        ..Call::default()
    };
    send(&app, call).await.fails(401, "unauthorized");
    for uri in [WHOAMI, TOOLS] {
        ann.go("GET", uri, NO).await.refused_bearer();
        bearer(&app, uri, "").await.refused_bearer();
        bearer(&app, uri, &token[4..]).await.refused_bearer();
        bearer(&app, uri, &format!("{token}A"))
            .await
            .refused_bearer();
        let unknown = format!("agt_{}", "A".repeat(43));
        bearer(&app, uri, &unknown).await.refused_bearer();
    }
    let both = Call {
        method: "GET",
        uri: WHOAMI,
        session: &ann.session,
        bearer: &token,
        ..Call::default()
    };
    assert_eq!(send(&app, both).await.is(200)["role"], "owner");
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn creating_a_grant_needs_a_recent_sign_in() {
    let (test, _, ann) = start().await;
    sqlx::query(
        "UPDATE sessions SET authenticated_at = now() - interval '11 minutes' \
         WHERE user_id = $1::uuid",
    )
    .bind(&ann.user)
    .execute(test.db().pool())
    .await
    .unwrap();
    let body = json!({ "name": "x", "scopes": ["tools:read"], "expires_in_days": 1 });
    ann.go("POST", GRANTS, body)
        .await
        .fails(403, "reauth_required");
    assert_eq!(ann.go("GET", GRANTS, NO).await.is(200)["grants"], json!([]));
    let invalid = json!({ "name": "", "scopes": ["tools:read"], "expires_in_days": 1 });
    let reauth = json!({ "password": PASSWORD });
    ann.go("POST", REAUTH, reauth).await.is(204);
    ann.go("POST", GRANTS, invalid)
        .await
        .fails(422, "validation_failed");
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn an_idempotency_key_is_refused_so_a_token_is_never_replayed() {
    let (test, app, ann) = start().await;
    let (grant, _) = ann.grant(&["tools:read"]).await;
    let uri = format!("{GRANTS}/{}", grant["id"].as_str().unwrap());
    let body = json!({ "name": "x", "scopes": ["tools:read"], "expires_in_days": 1 });
    for (method, uri, body) in [("POST", GRANTS, body), ("DELETE", uri.as_str(), NO)] {
        let call = Call {
            method,
            uri,
            session: &ann.session,
            csrf: &ann.csrf,
            key: "grant-1",
            body,
            ..Call::default()
        };
        send(&app, call)
            .await
            .fails(400, "idempotency_not_supported");
    }
    let listed = ann.go("GET", GRANTS, NO).await;
    assert_eq!(listed.is(200)["grants"], json!([grant]));
    assert_eq!(dump(test.db(), "idempotency_keys").await, "");
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e1_a_lowered_role_narrows_the_tools_at_once() {
    let (test, app, ann) = start().await;
    let bob = ann.join("bob@example.com", "admin").await;
    let (_, token) = bob.grant(&["tools:read", "tools:propose"]).await;
    let before = tool_names(&bearer(&app, TOOLS, &token).await);
    assert!(before.contains(&"clients.create".to_string()));
    assert!(before.contains(&"bank.list_transactions".to_string()));
    let uri = format!("{MEMBERS}/{}", bob.user);
    let lowered = ann.go("PATCH", &uri, json!({ "role": "readonly" })).await;
    assert_eq!(lowered.is(200)["role"], "readonly");
    let after = bearer(&app, TOOLS, &token).await;
    assert_eq!(tool_names(&after), READONLY_TOOLS);
    let effects = after.body["tools"].as_array().unwrap();
    assert!(effects.iter().all(|tool| tool["effect"] == "read"));
    assert_eq!(
        bearer(&app, WHOAMI, &token).await.is(200)["role"],
        "readonly"
    );
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e2_removing_the_member_ends_the_token_at_once() {
    let (test, app, ann) = start().await;
    let bob = ann.join("bob@example.com", "member").await;
    let (grant, token) = bob.grant(&["tools:read"]).await;
    assert_eq!(
        bearer(&app, WHOAMI, &token).await.is(200)["grant_id"],
        grant["id"]
    );
    let other = ann.go("GET", GRANTS, NO).await;
    assert_eq!(other.is(200)["grants"][0]["id"], grant["id"]);
    let uri = format!("{MEMBERS}/{}", bob.user);
    assert_eq!(ann.go("DELETE", &uri, NO).await.status, 204);
    bearer(&app, WHOAMI, &token).await.refused_bearer();
    bearer(&app, TOOLS, &token).await.refused_bearer();
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn members_cannot_revoke_others_but_owners_can() {
    let (test, app, ann) = start().await;
    let bob = ann.join("bob@example.com", "member").await;
    let (owned, owner_token) = ann.grant(&["tools:read"]).await;
    let (theirs, token) = bob.grant(&["tools:read"]).await;
    let listed = bob.go("GET", GRANTS, NO).await;
    assert_eq!(listed.is(200)["grants"], json!([theirs]));
    let uri = format!("{GRANTS}/{}", owned["id"].as_str().unwrap());
    bob.go("DELETE", &uri, NO).await.fails(404, "not_found");
    let bad = bob.go("DELETE", &format!("{GRANTS}/nope"), NO).await;
    bad.fails(400, "invalid_id");
    assert_eq!(bearer(&app, WHOAMI, &owner_token).await.status, 200);
    let uri = format!("{GRANTS}/{}", theirs["id"].as_str().unwrap());
    assert_eq!(ann.go("DELETE", &uri, NO).await.status, 204);
    bearer(&app, WHOAMI, &token).await.refused_bearer();
    test.drop_db().await.unwrap();
}
