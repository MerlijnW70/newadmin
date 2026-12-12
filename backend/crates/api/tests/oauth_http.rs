#![cfg(test)]

use std::net::SocketAddr;

use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request};
use config::{AppIdentity, Settings, WebauthnSettings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tool_names::{listed_names, role_tools};
use tower::ServiceExt;

#[path = "support/tool_names.rs"]
mod tool_names;

const ORIGIN: &str = "https://app.example.com";
const CB: &str = "https://client.example.com/cb";
const CB_FORM: &str = "https%3A%2F%2Fclient.example.com%2Fcb";
const VERIFIER: &str = "dBjftJeZ4CVP-mJ92K9qXJ4ToyrprmY3l5TQqY3n8Hw";
const CHALLENGE: &str = "eU7O5rW4UKOqHRXyzCQ7jH9VrDiq-4cy0kaqrdwPwH8";
const FORM: &str = "application/x-www-form-urlencoded";
const JSON: &str = "application/json";
const PEER: &str = "198.51.100.7:4000";
const READ: &str = "tools%3Aread";
const BOTH: &str = "tools%3Aread%20tools%3Apropose";

struct Reply {
    status: u16,
    headers: HeaderMap,
    body: Value,
}

impl Reply {
    fn is(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.body);
        &self.body
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(|value| value.to_str().unwrap())
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.is(status)["error"]["code"], code);
    }

    fn oauth(&self, status: u16, error: &str) {
        assert_eq!(self.is(status)["error"], error);
        assert_eq!(self.header("cache-control"), Some("no-store"));
    }

    fn text(&self, name: &str) -> String {
        self.body[name].as_str().unwrap().to_string()
    }
}

struct User {
    cookie: String,
    csrf: String,
    org: String,
}

type Headers<'a> = &'a [(&'a str, &'a str)];

fn app(db: &Db, oauth: bool) -> Router {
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

async fn send_at(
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

async fn send(app: &Router, call: (&str, &str), headers: Headers<'_>, body: &str) -> Reply {
    send_at(app, PEER, call, headers, body).await
}

async fn get(app: &Router, uri: &str) -> Reply {
    send(app, ("GET", uri), &[], "").await
}

async fn post(app: &Router, uri: &str, content_type: &str, body: &str) -> Reply {
    send(app, ("POST", uri), &[("content-type", content_type)], body).await
}

async fn signup(app: &Router, email: &str) -> User {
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

async fn as_user(app: &Router, user: &User, call: (&str, &str), body: Value) -> Reply {
    let headers = [
        ("cookie", user.cookie.as_str()),
        ("x-csrf-token", user.csrf.as_str()),
        ("content-type", JSON),
    ];
    send(app, call, &headers, &body.to_string()).await
}

async fn view(app: &Router, user: &User, id: &str) -> Reply {
    let uri = format!("/api/v1/oauth/requests/{id}");
    as_user(app, user, ("GET", &uri), Value::Null).await
}

async fn decide(app: &Router, user: &User, id: &str, body: Value) -> Reply {
    let uri = format!("/api/v1/oauth/requests/{id}/decision");
    as_user(app, user, ("POST", &uri), body).await
}

async fn client(app: &Router) -> String {
    let body = json!({ "client_name": "Fictional Desktop", "redirect_uris": [CB] });
    let reply = post(app, "/oauth/register", JSON, &body.to_string()).await;
    reply.is(201);
    reply.text("client_id")
}

fn authorize_uri(client_id: &str, redirect: &str, scope: &str) -> String {
    let resource = "https%3A%2F%2Fapp.example.com%2Fmcp";
    format!(
        "/oauth/authorize?client_id={client_id}&redirect_uri={redirect}&response_type=code\
         &code_challenge={CHALLENGE}&code_challenge_method=S256&scope={scope}\
         &resource={resource}&state=st-1"
    )
}

async fn request_id(app: &Router, client_id: &str, scope: &str) -> String {
    let reply = get(app, &authorize_uri(client_id, CB_FORM, scope)).await;
    assert_eq!(reply.status, 302);
    let prefix = format!("{ORIGIN}/oauth/consent?request=");
    let id = reply.header("location").unwrap().strip_prefix(&prefix);
    id.unwrap().to_string()
}

fn code_of(redirect_to: &str) -> String {
    let rest = redirect_to.strip_prefix(&format!("{CB}?code=")).unwrap();
    let (code, tail) = rest.split_once('&').unwrap();
    assert_eq!(tail, "state=st-1&iss=https%3A%2F%2Fapp.example.com");
    code.to_string()
}

async fn approve(app: &Router, user: &User, id: &str, org: &str) -> String {
    let body = json!({ "approve": true, "organization_id": org });
    let reply = decide(app, user, id, body).await;
    reply.is(200);
    code_of(&reply.text("redirect_to"))
}

async fn token(app: &Router, form: &str) -> Reply {
    post(app, "/oauth/token", FORM, form).await
}

fn code_form(client_id: &str, code: &str, verifier: &str) -> String {
    format!(
        "grant_type=authorization_code&code={code}&client_id={client_id}\
         &redirect_uri={CB_FORM}&code_verifier={verifier}"
    )
}

async fn redeem(app: &Router, client_id: &str, code: &str, verifier: &str) -> Reply {
    token(app, &code_form(client_id, code, verifier)).await
}

async fn mcp(app: &Router, access: &str, method: &str) -> Reply {
    let bearer = format!("Bearer {access}");
    let mut headers = vec![("content-type", JSON), ("accept", JSON)];
    if !access.is_empty() {
        headers.push(("authorization", bearer.as_str()));
    }
    let params = json!({ "protocolVersion": "2025-11-25", "capabilities": {} });
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    send(app, ("POST", "/mcp"), &headers, &body.to_string()).await
}

async fn sql(db: &Db, statement: &str) {
    sqlx::query(statement).execute(db.pool()).await.unwrap();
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
async fn r1_without_a_public_origin_every_oauth_route_is_unavailable() {
    let test = TestDb::create().await.unwrap();
    let app = app(test.db(), false);
    for uri in [
        "/.well-known/oauth-protected-resource",
        "/.well-known/oauth-protected-resource/mcp",
        "/.well-known/oauth-authorization-server",
        "/oauth/authorize?client_id=x",
    ] {
        get(&app, uri).await.fails(503, "oauth_unavailable");
    }
    for uri in ["/oauth/register", "/oauth/token", "/oauth/revoke"] {
        let reply = post(&app, uri, FORM, "token=x").await;
        reply.fails(503, "oauth_unavailable");
    }
    let user = signup(&app, "ann@example.com").await;
    let id = "00000000-0000-0000-0000-000000000001";
    view(&app, &user, id).await.fails(503, "oauth_unavailable");
    let deny = decide(&app, &user, id, json!({ "approve": false })).await;
    deny.fails(503, "oauth_unavailable");
    let challenge = mcp(&app, "", "initialize").await;
    let plain = Some("Bearer error=\"invalid_token\"");
    assert_eq!(challenge.header("www-authenticate"), plain);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r4_registration_errors_and_the_hourly_limit() {
    let test = TestDb::create().await.unwrap();
    let app = app(test.db(), true);
    let bad = post(&app, "/oauth/register", JSON, "{oops").await;
    assert_eq!(bad.is(400)["error"], "invalid_client_metadata");
    let body = json!({ "client_name": "x", "redirect_uris": ["http://client.example.com/cb"] });
    let reply = post(&app, "/oauth/register", JSON, &body.to_string()).await;
    assert_eq!(reply.is(400)["error"], "invalid_redirect_uri");
    for _ in 0..18 {
        client(&app).await;
    }
    let body = json!({ "client_name": "x", "redirect_uris": [CB] }).to_string();
    let limited = post(&app, "/oauth/register", JSON, &body).await;
    limited.fails(429, "rate_limited");
    let call = ("POST", "/oauth/register");
    let other = send_at(
        &app,
        "198.51.100.8:1",
        call,
        &[("content-type", JSON)],
        &body,
    );
    other.await.is(201);
    test.drop_db().await.unwrap();
}

#[tokio::test]
async fn r6_consent_needs_a_recent_session_csrf_membership_and_a_live_request() {
    let test = TestDb::create().await.unwrap();
    let app = app(test.db(), true);
    let user = signup(&app, "ann@example.com").await;
    let other = signup(&app, "bob@example.com").await;
    let client_id = client(&app).await;
    let id = request_id(&app, &client_id, READ).await;
    let foreign = json!({ "approve": true, "organization_id": other.org });
    let outsider = decide(&app, &user, &id, foreign).await;
    outsider.fails(403, "forbidden");
    let missing = decide(&app, &user, &id, json!({ "approve": true })).await;
    missing.fails(422, "validation_failed");
    let uri = format!("/api/v1/oauth/requests/{id}/decision");
    let deny = json!({ "approve": false }).to_string();
    let bare = [("cookie", user.cookie.as_str()), ("content-type", JSON)];
    send(&app, ("POST", &uri), &bare, &deny)
        .await
        .fails(403, "csrf_failed");
    let keyed = [
        bare[0],
        bare[1],
        ("x-csrf-token", user.csrf.as_str()),
        ("idempotency-key", "k-1"),
    ];
    let reply = send(&app, ("POST", &uri), &keyed, &deny).await;
    reply.fails(400, "idempotency_not_supported");
    let stale = "UPDATE sessions SET authenticated_at = now() - interval '11 minutes'";
    sql(test.db(), stale).await;
    let late = decide(&app, &user, &id, json!({ "approve": false })).await;
    late.fails(403, "reauth_required");
    view(&app, &user, &id).await.is(200);
    sql(test.db(), "UPDATE sessions SET authenticated_at = now()").await;
    let denied = decide(&app, &user, &id, json!({ "approve": false })).await;
    let reason = "The%20user%20denied%20the%20authorization%20request";
    let expected = format!("{CB}?error=access_denied&error_description={reason}&state=st-1&iss=");
    denied.is(200);
    assert!(denied.text("redirect_to").starts_with(&expected));
    let again = decide(&app, &user, &id, json!({ "approve": false })).await;
    again.fails(410, "oauth_request_expired");
    for gone in [id.as_str(), "00000000-0000-0000-0000-000000000001"] {
        let reply = view(&app, &user, gone).await;
        reply.fails(410, "oauth_request_expired");
    }
    view(&app, &user, "x").await.fails(400, "invalid_id");
    let anonymous = get(&app, &format!("/api/v1/oauth/requests/{id}")).await;
    anonymous.fails(401, "unauthorized");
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
