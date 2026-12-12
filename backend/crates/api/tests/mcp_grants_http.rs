#![cfg(test)]

use kernel::MembershipRole as R;
use mcp_client::{Reply, World, ask, create_client, names};
use proposals::{apply_proposal, get_proposal};
use serde_json::json;
use sqlx::types::Uuid;
use tool_names::role_tools;

#[path = "support/tool_names.rs"]
mod tool_names;

#[path = "support/mcp_client.rs"]
pub mod mcp_client;

fn unknown_tool(reply: &Reply) {
    let expected = json!({ "code": -32602, "message": "unknown tool" });
    assert_eq!(reply.is(200)["error"], expected);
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
        let spec = tools::tool(name);
        assert_eq!(spec.unwrap().effect, tools::Effect::Read, "{name}");
    }
    assert_eq!(listed, role_tools(R::ReadOnly));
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
