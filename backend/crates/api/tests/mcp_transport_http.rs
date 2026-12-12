#![cfg(test)]

use agents::RevokeGrant;
use commands::execute;
use kernel::MembershipRole as R;
use mcp_client::{JSON, NAME, World, ask, create_client, names, post, post_with, rpc, send};
use serde_json::{Value, json};

#[path = "support/tool_names.rs"]
pub mod tool_names;

#[path = "support/mcp_client.rs"]
pub mod mcp_client;

const CHALLENGE: &str = "Bearer error=\"invalid_token\"";
const PUBLIC: &str = "https://app.example.com";
const LISTED: &str = "https://agent.example.com";
const WELL_KNOWN: &str = "/.well-known/oauth-protected-resource/mcp";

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
