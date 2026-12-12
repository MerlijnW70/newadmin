#![cfg(test)]

use db::TestDb;
use oauth_flow::{
    CB, FORM, JSON, READ, app, client, decide, get, mcp, post, request_id, send, send_at, signup,
    sql, view,
};
use serde_json::json;

#[path = "support/oauth_flow.rs"]
pub mod oauth_flow;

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
