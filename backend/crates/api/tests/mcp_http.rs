#![cfg(test)]

use agents::{CreateGrant, RevokeGrant};
use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request};
use commands::execute;
use config::{AppIdentity, Settings, WebauthnSettings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use kernel::{Actor, ActorKind, MembershipRole as R, TenantId, UserId};
use proposals::{apply_proposal, get_proposal};
use serde_json::{Value, json};
use sqlx::types::Uuid;
use tower::ServiceExt;

const NAME: &str = "Test App";
const JSON: &str = "application/json";
const CHALLENGE: &str = "Bearer error=\"invalid_token\"";
const PUBLIC: &str = "https://app.example.com";
const LISTED: &str = "https://agent.example.com";
const WELL_KNOWN: &str = "/.well-known/oauth-protected-resource/mcp";

struct Reply {
    status: u16,
    headers: HeaderMap,
    body: Value,
    text: String,
}

impl Reply {
    fn is(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.text);
        &self.body
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(|value| value.to_str().unwrap())
    }
}

struct World {
    test_db: TestDb,
    org: TenantId,
    owner: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Fictional', 'fictional') \
                   RETURNING id";
        let org = sqlx::query_scalar(sql).fetch_one(test_db.db().pool()).await;
        let mut world = World {
            org: TenantId::from_uuid(org.unwrap()),
            owner: UserId::from_uuid(Uuid::nil()),
            test_db,
        };
        world.owner = world.member("owner@example.com", R::Owner).await;
        world
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    fn app(&self, pairs: &[(&str, &str)]) -> Router {
        let owned: Vec<(String, String)> = pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        let lookup = move |name: &str| {
            let found = owned.iter().find(|(key, _)| key == name);
            found.map(|(_, value)| value.clone())
        };
        let mut settings = Settings::from_lookup(&lookup).unwrap();
        settings.webauthn = WebauthnSettings::from_lookup(&lookup, NAME).unwrap();
        let identity = AppIdentity {
            name: NAME.into(),
            slug: "test-app".into(),
        };
        build_router(AppState::new(identity, settings, Some(self.db().clone())))
    }

    async fn member(&self, email: &str, role: R) -> UserId {
        let sql = "INSERT INTO users (email, display_name) VALUES ($1, $1) RETURNING id";
        let id = sqlx::query_scalar(sql)
            .bind(email)
            .fetch_one(self.db().pool());
        let user = UserId::from_uuid(id.await.unwrap());
        let sql = "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, $3)";
        sqlx::query(sql)
            .bind(self.org.as_uuid())
            .bind(user.as_uuid())
            .bind(role.as_str())
            .execute(self.db().pool())
            .await
            .unwrap();
        user
    }

    fn human(user: UserId) -> Actor {
        Actor {
            user_id: user,
            kind: ActorKind::Human,
        }
    }

    async fn grant(&self, user: UserId, role: R, scopes: &[&str]) -> (Uuid, String) {
        let input = CreateGrant {
            name: "Fictional agent".into(),
            scopes: scopes.iter().map(|scope| scope.to_string()).collect(),
            tool_allowlist: None,
            expires_in_days: 30,
        };
        let created = execute(self.db(), World::human(user), self.org, role, input).await;
        let created = created.unwrap();
        (created.grant.id, created.token.encode())
    }

    async fn token(&self, scopes: &[&str]) -> String {
        self.grant(self.owner, R::Owner, scopes).await.1
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

async fn send(app: &Router, method: &str, headers: &[(&str, &str)], body: &str) -> Reply {
    let mut builder = Request::builder().method(method).uri("/mcp");
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let request = builder.body(Body::from(body.to_string())).unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    Reply {
        status,
        headers,
        body,
        text,
    }
}

fn rpc(id: u64, method: &str, params: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

async fn post(app: &Router, token: &str, body: &str) -> Reply {
    let headers = [
        ("content-type", JSON),
        ("accept", "application/json, text/event-stream"),
        ("mcp-protocol-version", "2025-11-25"),
    ];
    post_with(app, token, &headers, body).await
}

async fn post_with(app: &Router, token: &str, extra: &[(&str, &str)], body: &str) -> Reply {
    let bearer = format!("Bearer {token}");
    let mut headers = vec![("authorization", bearer.as_str())];
    headers.extend_from_slice(extra);
    send(app, "POST", &headers, body).await
}

fn names(reply: &Reply) -> Vec<String> {
    let tools = reply.is(200)["result"]["tools"].as_array().unwrap();
    tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect()
}

fn unknown_tool(reply: &Reply) {
    let expected = json!({ "code": -32602, "message": "unknown tool" });
    assert_eq!(reply.is(200)["error"], expected);
}

async fn ask(app: &Router, token: &str, method: &str, params: Value) -> Reply {
    post(app, token, &rpc(1, method, params)).await
}

fn create_client() -> Value {
    json!({
        "name": "clients.create",
        "arguments": { "input": { "kind": "company", "name": "Fictional Mill BV" } },
    })
}

#[tokio::test]
async fn r1_r6_a_full_session_runs_over_http() {
    let w = World::new().await;
    let app = w.app(&[]);
    let token = w.token(&["tools:read", "tools:propose"]).await;
    let params = json!({ "protocolVersion": "2025-06-18", "capabilities": {} });
    let init = rpc(1, "initialize", params);
    let reply = post(&app, &token, &init).await;
    assert_eq!(reply.header("content-type"), Some(JSON));
    let result = &reply.is(200)["result"];
    assert_eq!(reply.body["id"], 1);
    assert_eq!(result["protocolVersion"], "2025-06-18");
    assert_eq!(result["serverInfo"]["name"], NAME);
    let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string();
    let reply = post(&app, &token, &note).await;
    assert_eq!((reply.status, reply.text.as_str()), (202, ""));
    let listed = post(&app, &token, &rpc(2, "tools/list", json!({}))).await;
    let every: Vec<&str> = tools::registry().iter().map(|spec| spec.name).collect();
    assert_eq!(names(&listed), every);
    assert_eq!(listed.body["result"].get("nextCursor"), None);
    let read = json!({ "name": "clients.list", "arguments": {} });
    let result = ask(&app, &token, "tools/call", read).await.is(200)["result"].clone();
    assert_eq!(result["isError"], false);
    assert_eq!(result["structuredContent"]["clients"], json!([]));
    let reply = ask(&app, &token, "tools/call", create_client()).await;
    let output = &reply.is(200)["result"]["structuredContent"];
    assert_eq!(output["status"], "pending");
    let pong = json!({ "jsonrpc": "2.0", "id": 5, "result": {} });
    assert_eq!(
        post(&app, &token, &rpc(5, "ping", json!({}))).await.is(200),
        &pong
    );
    let reply = post(&app, &token, &rpc(6, "resources/list", json!({}))).await;
    assert_eq!(reply.is(200)["error"]["code"], -32601);
    let parse = post(&app, &token, "{oops").await;
    let expected = json!({
        "jsonrpc": "2.0",
        "id": null,
        "error": { "code": -32700, "message": "Parse error" },
    });
    assert_eq!(parse.is(400), &expected);
    let batch = format!("[{}]", rpc(7, "ping", json!({})));
    let reply = post(&app, &token, &batch).await;
    assert_eq!(reply.is(400)["error"]["code"], -32600);
    w.drop().await;
}

#[tokio::test]
async fn r6_e4_a_missing_invalid_or_revoked_token_is_401_with_the_challenge() {
    let w = World::new().await;
    let app = w.app(&[]);
    let headers = [("content-type", JSON), ("accept", JSON)];
    let ping = rpc(1, "ping", json!({}));
    let metadata = format!("Bearer resource_metadata=\"{PUBLIC}{WELL_KNOWN}\"");
    let invalid = format!("{metadata}, error=\"invalid_token\"");
    let oauth = w.app(&[("APP_PUBLIC_ORIGIN", PUBLIC)]);
    for (app, missing, wrong) in [(&app, CHALLENGE, CHALLENGE), (&oauth, &metadata, &invalid)] {
        let reply = send(app, "POST", &headers, &ping).await;
        assert_eq!(reply.is(401)["error"]["code"], "agent_token_invalid");
        assert_eq!(reply.header("www-authenticate"), Some(missing));
        let unknown = format!("agt_{}", "A".repeat(43));
        for token in [unknown.as_str(), "not-a-token"] {
            let reply = post(app, token, &ping).await;
            assert_eq!(reply.status, 401);
            assert_eq!(reply.header("www-authenticate"), Some(wrong));
        }
    }
    let (grant, token) = w.grant(w.owner, R::Owner, &["tools:read"]).await;
    let init = rpc(1, "initialize", json!({ "protocolVersion": "2025-11-25" }));
    post(&app, &token, &init).await.is(200);
    post(&app, &token, &ping).await.is(200);
    let revoke = RevokeGrant { grant_id: grant };
    let revoked = execute(w.db(), World::human(w.owner), w.org, R::Owner, revoke);
    revoked.await.unwrap();
    let revoked = post(&app, &token, &ping).await;
    assert_eq!(revoked.is(401)["error"]["code"], "agent_token_invalid");
    assert_eq!(revoked.header("www-authenticate"), Some(CHALLENGE));
    w.drop().await;
}

#[tokio::test]
async fn r6_origins_must_be_the_public_or_a_listed_one() {
    let w = World::new().await;
    let pairs = [
        ("APP_PUBLIC_ORIGIN", PUBLIC),
        ("APP_MCP_ALLOWED_ORIGINS", LISTED),
    ];
    let app = w.app(&pairs);
    let token = w.token(&["tools:read"]).await;
    let ping = rpc(1, "ping", json!({}));
    let base = [("content-type", JSON), ("accept", JSON)];
    for origin in [PUBLIC, LISTED] {
        let headers = [base[0], base[1], ("origin", origin)];
        post_with(&app, &token, &headers, &ping).await.is(200);
    }
    post_with(&app, &token, &base, &ping).await.is(200);
    let evil = [base[0], base[1], ("origin", "https://evil.example.net")];
    let reply = post_with(&app, &token, &evil, &ping).await;
    assert_eq!(reply.is(403)["error"]["code"], "forbidden");
    send(&app, "POST", &evil, &ping).await.is(403);
    let public = [base[0], base[1], ("origin", PUBLIC)];
    post_with(&w.app(&[]), &token, &public, &ping).await.is(403);
    w.drop().await;
}

#[tokio::test]
async fn r6_get_and_delete_are_405_allowing_post() {
    let w = World::new().await;
    let app = w.app(&[]);
    let token = w.token(&["tools:read"]).await;
    let bearer = format!("Bearer {token}");
    for method in ["GET", "DELETE"] {
        let headers = [
            ("authorization", bearer.as_str()),
            ("accept", "text/event-stream"),
        ];
        let reply = send(&app, method, &headers, "").await;
        assert_eq!(
            reply.is(405)["error"]["code"],
            "method_not_allowed",
            "{method}"
        );
        assert_eq!(reply.header("allow"), Some("POST"), "{method}");
    }
    w.drop().await;
}

#[tokio::test]
async fn r6_content_type_and_accept_are_checked() {
    let w = World::new().await;
    let app = w.app(&[]);
    let token = w.token(&["tools:read"]).await;
    let ping = rpc(1, "ping", json!({}));
    let text = [("content-type", "text/plain"), ("accept", JSON)];
    let reply = post_with(&app, &token, &text, &ping).await;
    assert_eq!(reply.is(415)["error"]["code"], "unsupported_media_type");
    post_with(&app, &token, &[("accept", JSON)], &ping)
        .await
        .is(415);
    let html = [("content-type", JSON), ("accept", "text/html")];
    let reply = post_with(&app, &token, &html, &ping).await;
    let expected = json!({
        "code": "not_acceptable",
        "message": "The response can only be application/json",
        "request_id": reply.header("x-request-id").unwrap(),
    });
    assert_eq!(reply.is(406)["error"], expected);
    post_with(&app, &token, &[("content-type", JSON)], &ping)
        .await
        .is(406);
    let any = [
        ("content-type", "application/json; charset=utf-8"),
        ("accept", "*/*"),
    ];
    post_with(&app, &token, &any, &ping).await.is(200);
    w.drop().await;
}

#[tokio::test]
async fn r2_r6_the_version_header_must_be_supported_after_initialize() {
    let w = World::new().await;
    let app = w.app(&[]);
    let token = w.token(&["tools:read"]).await;
    let base = [("content-type", JSON), ("accept", JSON)];
    let ping = rpc(7, "ping", json!({}));
    post_with(&app, &token, &base, &ping).await.is(200);
    for version in ["2025-11-25", "2025-06-18", "2025-03-26"] {
        let headers = [base[0], base[1], ("mcp-protocol-version", version)];
        post_with(&app, &token, &headers, &ping).await.is(200);
    }
    let old = [base[0], base[1], ("mcp-protocol-version", "2024-11-05")];
    let expected = json!({
        "jsonrpc": "2.0",
        "id": 7,
        "error": { "code": -32600, "message": "Unsupported protocol version" },
    });
    assert_eq!(
        post_with(&app, &token, &old, &ping).await.is(400),
        &expected
    );
    let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string();
    let reply = post_with(&app, &token, &old, &note).await;
    assert_eq!(reply.is(400)["id"], Value::Null);
    let init = rpc(8, "initialize", json!({ "protocolVersion": "2025-03-26" }));
    let reply = post_with(&app, &token, &old, &init).await;
    assert_eq!(reply.is(200)["result"]["protocolVersion"], "2025-03-26");
    w.drop().await;
}

#[tokio::test]
async fn r5_r6_tool_calls_above_the_limit_are_429_with_retry_after() {
    let w = World::new().await;
    let app = w.app(&[("APP_MCP_CALLS_PER_MINUTE", "2")]);
    let token = w.token(&["tools:read", "tools:propose"]).await;
    let read = json!({ "name": "clients.list", "arguments": {} });
    ask(&app, &token, "tools/call", read.clone()).await.is(200);
    let drop = json!({ "name": "clients.drop" });
    unknown_tool(&ask(&app, &token, "tools/call", drop).await);
    let limited = ask(&app, &token, "tools/call", create_client()).await;
    assert_eq!(limited.is(429)["error"]["code"], "rate_limited");
    let seconds: u64 = limited.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=60).contains(&seconds), "{seconds}");
    let sql = "SELECT count(*) FROM ai_proposals";
    let proposals: i64 = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(proposals, 0);
    for method in ["ping", "tools/list", "ping", "tools/list"] {
        ask(&app, &token, method, json!({})).await.is(200);
    }
    let other = w.token(&["tools:read"]).await;
    ask(&app, &other, "tools/call", read).await.is(200);
    w.drop().await;
}

#[tokio::test]
async fn r6_mcp_is_exempt_from_csrf_and_idempotency_and_bounded_by_the_body_limit() {
    let w = World::new().await;
    let app = w.app(&[("APP_BODY_LIMIT_BYTES", "1024")]);
    let token = w.token(&["tools:read"]).await;
    let ping = rpc(1, "ping", json!({}));
    let base = [("content-type", JSON), ("accept", JSON)];
    let cookie = [base[0], base[1], ("cookie", "session=fictional-session")];
    post_with(&app, &token, &cookie, &ping).await.is(200);
    let keyed = [base[0], base[1], ("idempotency-key", "fictional-key-1")];
    let first = post_with(&app, &token, &keyed, &ping).await;
    first.is(200);
    assert_eq!(first.header("idempotent-replayed"), None);
    let second = post_with(&app, &token, &keyed, &rpc(2, "ping", json!({}))).await;
    assert_eq!(second.is(200)["id"], 2);
    let pad = json!({ "pad": "x".repeat(2048) });
    let reply = post_with(&app, &token, &base, &rpc(3, "ping", pad)).await;
    assert_eq!(reply.is(413)["error"]["code"], "payload_too_large");
    w.drop().await;
}

#[tokio::test]
async fn e1_a_read_only_grant_sees_and_calls_no_write_tools() {
    let w = World::new().await;
    let app = w.app(&[]);
    let token = w.token(&["tools:read"]).await;
    let listed = names(&ask(&app, &token, "tools/list", json!({})).await);
    let reads = tools::registry()
        .iter()
        .filter(|spec| spec.effect == tools::Effect::Read);
    let reads: Vec<String> = reads.map(|spec| spec.name.to_string()).collect();
    assert_eq!(listed, reads);
    unknown_tool(&ask(&app, &token, "tools/call", create_client()).await);
    w.drop().await;
}

#[tokio::test]
async fn e2_a_readonly_members_propose_grant_sees_no_write_tools() {
    let w = World::new().await;
    let app = w.app(&[]);
    let viewer = w.member("viewer@example.com", R::ReadOnly).await;
    let scopes = ["tools:read", "tools:propose"];
    let (_, token) = w.grant(viewer, R::ReadOnly, &scopes).await;
    let listed = names(&ask(&app, &token, "tools/list", json!({})).await);
    for name in &listed {
        let spec = tools::registry().iter().find(|spec| spec.name == name);
        assert_eq!(spec.unwrap().effect, tools::Effect::Read, "{name}");
    }
    assert_eq!(listed.len(), 10);
    assert!(listed.contains(&"peppol.transmissions".to_string()));
    assert!(listed.contains(&"mail.messages".to_string()));
    unknown_tool(&ask(&app, &token, "tools/call", create_client()).await);
    w.drop().await;
}

#[tokio::test]
async fn e3_the_agent_never_approves_its_own_proposal() {
    let w = World::new().await;
    let app = w.app(&[]);
    let token = w.token(&["tools:read", "tools:propose"]).await;
    let reply = ask(&app, &token, "tools/call", create_client()).await;
    let output = &reply.is(200)["result"]["structuredContent"];
    assert_eq!(output["status"], "pending");
    assert_eq!(output["approval"], "pending_review");
    let id: Uuid = serde_json::from_value(output["proposal_id"].clone()).unwrap();
    let listed = names(&ask(&app, &token, "tools/list", json!({})).await);
    assert!(
        listed.iter().all(|name| !name.contains("proposal")),
        "{listed:?}"
    );
    for tool in [
        "ai.apply_proposal",
        "proposals.apply",
        "ai.acknowledge_proposal",
    ] {
        let params = json!({ "name": tool, "arguments": { "id": id, "expected_version": 1 } });
        unknown_tool(&ask(&app, &token, "tools/call", params).await);
    }
    let pending = get_proposal(w.db(), w.org, id).await.unwrap();
    assert_eq!(
        (pending.status.as_str(), pending.decided_by),
        ("pending", None)
    );
    let applied = apply_proposal(w.db(), w.owner, w.org, R::Owner, id, pending.version).await;
    let applied = applied.unwrap();
    assert_eq!(applied.status, "applied");
    assert_eq!(applied.approval, "human_approved");
    assert_eq!(applied.decided_by, Some(w.owner));
    w.drop().await;
}
