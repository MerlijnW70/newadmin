#![cfg(test)]

use axum::Router;
use db::TestDb;
use oauth_flow::{
    CB, CB_FORM, FORM, JSON, ORIGIN, READ, Reply, app, approve, authorize_uri, client, get, mcp,
    post, request_id, send, signup, sql, token, view,
};
use serde_json::json;
use tool_names::{listed_names, role_tools};

#[path = "support/tool_names.rs"]
mod tool_names;

#[path = "support/oauth_flow.rs"]
pub mod oauth_flow;

const VERIFIER: &str = "dBjftJeZ4CVP-mJ92K9qXJ4ToyrprmY3l5TQqY3n8Hw";

const BOTH: &str = "tools%3Aread%20tools%3Apropose";

fn code_form(client_id: &str, code: &str, verifier: &str) -> String {
    format!(
        "grant_type=authorization_code&code={code}&client_id={client_id}\
         &redirect_uri={CB_FORM}&code_verifier={verifier}"
    )
}

async fn redeem(app: &Router, client_id: &str, code: &str, verifier: &str) -> Reply {
    token(app, &code_form(client_id, code, verifier)).await
}

#[tokio::test]
async fn r3_r11_the_full_flow_runs_from_challenge_to_revocation() {
    let test = TestDb::create().await.unwrap();
    let app = app(test.db(), true);
    let challenge = mcp(&app, "", "initialize").await;
    let metadata_url = format!("{ORIGIN}/.well-known/oauth-protected-resource/mcp");
    let expected = format!("Bearer resource_metadata=\"{metadata_url}\"");
    let header = challenge.header("www-authenticate");
    assert_eq!(header, Some(expected.as_str()));
    let resource = get(&app, metadata_url.strip_prefix(ORIGIN).unwrap()).await;
    let expected = json!({
        "resource": "https://app.example.com/mcp",
        "authorization_servers": [ORIGIN],
        "scopes_supported": ["tools:read", "tools:propose"],
        "bearer_methods_supported": ["header"],
    });
    assert_eq!(resource.is(200), &expected);
    let root = get(&app, "/.well-known/oauth-protected-resource").await;
    assert_eq!(root.is(200), &expected);
    let server = get(&app, "/.well-known/oauth-authorization-server").await;
    let expected = json!({
        "issuer": ORIGIN,
        "authorization_endpoint": "https://app.example.com/oauth/authorize",
        "token_endpoint": "https://app.example.com/oauth/token",
        "registration_endpoint": "https://app.example.com/oauth/register",
        "revocation_endpoint": "https://app.example.com/oauth/revoke",
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "scopes_supported": ["tools:read", "tools:propose"],
        "authorization_response_iss_parameter_supported": true,
    });
    assert_eq!(server.is(200), &expected);
    let user = signup(&app, "ann@example.com").await;
    let client_id = client(&app).await;
    let id = request_id(&app, &client_id, BOTH).await;
    let shown = view(&app, &user, &id).await;
    let body = shown.is(200);
    assert_eq!(body["client_name"], "Fictional Desktop");
    assert_eq!(body["redirect_host"], "client.example.com");
    assert_eq!(body["scopes"], json!(["tools:read", "tools:propose"]));
    let organization = &body["organizations"][0];
    assert_eq!(organization["id"], user.org.as_str());
    assert_eq!(organization["role"], "owner");
    let all = tools::registry().len();
    assert_eq!(organization["tools"].as_array().unwrap().len(), all);
    let code = approve(&app, &user, &id, &user.org).await;
    let tokens = redeem(&app, &client_id, &code, VERIFIER).await;
    assert_eq!(tokens.header("cache-control"), Some("no-store"));
    let body = tokens.is(200);
    assert_eq!(body["token_type"], "Bearer");
    assert_eq!(body["expires_in"], 3600);
    assert_eq!(body["scope"], "tools:read tools:propose");
    let access = tokens.text("access_token");
    let init = mcp(&app, &access, "initialize").await;
    assert_eq!(init.is(200)["result"]["serverInfo"]["name"], "Test App");
    let listed = listed_names(&mcp(&app, &access, "tools/list").await.is(200)["result"]["tools"]);
    assert_eq!(listed.len(), all);
    let refresh = tokens.text("refresh_token");
    let form = format!("grant_type=refresh_token&refresh_token={refresh}&client_id={client_id}");
    let rotated = token(&app, &form).await;
    assert_eq!(rotated.header("cache-control"), Some("no-store"));
    let fresh = rotated.text("access_token");
    mcp(&app, &fresh, "tools/list").await.is(200);
    let refresh = rotated.text("refresh_token");
    let form = format!("token={refresh}&client_id={client_id}");
    assert_eq!(post(&app, "/oauth/revoke", FORM, &form).await.status, 200);
    let after = mcp(&app, &fresh, "tools/list").await;
    after.fails(401, "agent_token_invalid");
    let header = after.header("www-authenticate").unwrap();
    assert!(header.ends_with(", error=\"invalid_token\""), "{header}");
    let form = format!("grant_type=refresh_token&refresh_token={refresh}&client_id={client_id}");
    token(&app, &form).await.oauth(400, "invalid_grant");
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r7_r8_the_token_endpoint_speaks_rfc_6749_and_is_limited_per_ip() {
    let test = TestDb::create().await.unwrap();
    let app = app(test.db(), true);
    let user = signup(&app, "ann@example.com").await;
    let client_id = client(&app).await;
    post(&app, "/oauth/token", JSON, "{}")
        .await
        .oauth(400, "invalid_request");
    let password = "grant_type=password";
    token(&app, password)
        .await
        .oauth(400, "unsupported_grant_type");
    let unknown = "grant_type=refresh_token&refresh_token=agt_x&client_id=unknown";
    token(&app, unknown).await.oauth(401, "invalid_client");
    let id = request_id(&app, &client_id, READ).await;
    let code = approve(&app, &user, &id, &user.org).await;
    let headers = [("content-type", FORM), ("cookie", user.cookie.as_str())];
    let form = code_form(&client_id, &code, VERIFIER);
    send(&app, ("POST", "/oauth/token"), &headers, &form)
        .await
        .is(200);
    for _ in 0..56 {
        token(&app, password)
            .await
            .oauth(400, "unsupported_grant_type");
    }
    token(&app, password).await.fails(429, "rate_limited");
    let revoke = ("POST", "/oauth/revoke");
    let reply = send(&app, revoke, &headers, "token=agt_unknown&client_id=x").await;
    assert_eq!(reply.status, 200);
    assert_eq!(post(&app, "/oauth/revoke", JSON, "{}").await.status, 200);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e1_e2_intercepted_codes_and_unregistered_redirects_go_nowhere() {
    let test = TestDb::create().await.unwrap();
    let app = app(test.db(), true);
    let user = signup(&app, "ann@example.com").await;
    let client_id = client(&app).await;
    let id = request_id(&app, &client_id, READ).await;
    let code = approve(&app, &user, &id, &user.org).await;
    let stolen = redeem(&app, &client_id, &code, &"A".repeat(43)).await;
    stolen.oauth(400, "invalid_grant");
    let form = format!("grant_type=authorization_code&code={code}&client_id={client_id}");
    token(&app, &form).await.oauth(400, "invalid_request");
    redeem(&app, &client_id, &code, VERIFIER).await.is(200);
    let evil = "https%3A%2F%2Fevil.example.net%2Fcb";
    let reply = get(&app, &authorize_uri(&client_id, evil, READ)).await;
    reply.fails(400, "oauth_redirect_uri_invalid");
    assert_eq!(reply.header("location"), None);
    let reply = get(&app, &authorize_uri("unknown", evil, READ)).await;
    reply.fails(400, "oauth_client_unknown");
    assert_eq!(reply.header("location"), None);
    let later = get(&app, &authorize_uri(&client_id, CB_FORM, "tools%3Awrite")).await;
    assert_eq!(later.status, 302);
    let location = later.header("location").unwrap();
    let invalid_scope = format!("{CB}?error=invalid_scope&");
    assert!(location.starts_with(&invalid_scope), "{location}");
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn e3_e4_audience_and_the_role_ceiling_hold_at_mcp() {
    let test = TestDb::create().await.unwrap();
    let app = app(test.db(), true);
    let owner = signup(&app, "ann@example.com").await;
    let viewer = signup(&app, "bob@example.com").await;
    sqlx::query(
        "INSERT INTO memberships (organization_id, user_id, role) \
         SELECT $1::uuid, user_id, 'readonly' FROM memberships WHERE organization_id = $2::uuid",
    )
    .bind(&owner.org)
    .bind(&viewer.org)
    .execute(test.db().pool())
    .await
    .unwrap();
    let client_id = client(&app).await;
    let id = request_id(&app, &client_id, BOTH).await;
    let shown = view(&app, &viewer, &id).await;
    let orgs = shown.is(200)["organizations"].as_array().unwrap();
    let readonly = orgs.iter().find(|o| o["role"] == "readonly").unwrap();
    let code = approve(&app, &viewer, &id, &owner.org).await;
    let access = redeem(&app, &client_id, &code, VERIFIER)
        .await
        .text("access_token");
    let listed = listed_names(&mcp(&app, &access, "tools/list").await.is(200)["result"]["tools"]);
    assert_eq!(listed, role_tools(kernel::MembershipRole::ReadOnly));
    assert_eq!(readonly["tools"], json!(listed));
    let other = "UPDATE agent_grants SET resource = 'https://other.example.com/mcp'";
    sql(test.db(), other).await;
    let refused = mcp(&app, &access, "tools/list").await;
    refused.fails(401, "agent_token_invalid");
    test.drop_db().await.unwrap();
}
