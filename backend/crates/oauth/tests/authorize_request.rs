#![cfg(test)]

use agents::AgentScope;
use authorize_world::{CB, CHALLENGE, ISS, ORIGIN, World};
use kernel::AppError;
use oauth::authorize::{REQUEST_TTL_SECS, error_redirect};
use oauth::redirect::encode_component;
use oauth::{AuthorizeRejection, OauthError, StoredRequest, load_request};
use sqlx::types::Uuid;

#[path = "support/authorize_world.rs"]
pub mod authorize_world;

fn shown(result: Result<String, AuthorizeRejection>) -> &'static str {
    match result {
        Err(AuthorizeRejection::Shown(AppError::BadRequest { code, .. })) => code.as_str(),
        other => {
            panic!("expected Err(AuthorizeRejection::Shown(AppError::BadRequest)), got {other:?}")
        }
    }
}

fn redirected(result: Result<String, AuthorizeRejection>) -> String {
    match result {
        Err(AuthorizeRejection::Redirect(url)) => url,
        other => panic!("expected Err(AuthorizeRejection::Redirect), got {other:?}"),
    }
}

fn redirect_error(error: &str, description: &str) -> String {
    let description = encode_component(description);
    format!("{CB}?error={error}&error_description={description}&state=st-1&{ISS}")
}

#[tokio::test]
async fn r5_a_valid_request_is_stored_and_sent_to_consent() {
    let w = World::new().await;
    let id = w.request().await;
    let stored = load_request(w.db(), id).await.unwrap().unwrap();
    let expected = StoredRequest {
        client_id: w.client_id.clone(),
        redirect_uri: CB.into(),
        scopes: vec![AgentScope::Read, AgentScope::Propose],
        state: "st-1".into(),
        code_challenge: CHALLENGE.into(),
        resource: format!("{ORIGIN}/mcp"),
    };
    assert_eq!(stored, expected);
    let sql = "SELECT round(extract(epoch FROM expires_at - now()))::int FROM oauth_requests";
    let ttl: i32 = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert!(
        (REQUEST_TTL_SECS - 5..=REQUEST_TTL_SECS).contains(&ttl),
        "{ttl}"
    );
    assert_eq!(REQUEST_TTL_SECS, 600);
    let scope = w
        .changed("scope", Some("tools:read tools:read"))
        .await
        .unwrap();
    assert!(scope.starts_with(&format!("{ORIGIN}/oauth/consent?request=")));
    let loopback = w
        .changed("redirect_uri", Some("http://127.0.0.1:53682/cb"))
        .await;
    assert!(loopback.is_ok());
    sqlx::query("UPDATE oauth_requests SET expires_at = now() - interval '1 second' WHERE id = $1")
        .bind(id)
        .execute(w.db().pool())
        .await
        .unwrap();
    assert_eq!(load_request(w.db(), id).await.unwrap(), None);
    assert_eq!(load_request(w.db(), Uuid::nil()).await.unwrap(), None);
    w.drop().await;
}

#[tokio::test]
async fn r5_e2_unknown_clients_and_redirects_are_shown_never_redirected() {
    let w = World::new().await;
    let unknown = w.changed("client_id", Some("unknown-client")).await;
    assert_eq!(shown(unknown), "oauth_client_unknown");
    let broken = vec![
        ("client_id", "unknown-client".to_string()),
        ("redirect_uri", "https://evil.example.net/cb".to_string()),
    ];
    assert_eq!(shown(w.ask(broken).await), "oauth_client_unknown");
    assert_eq!(
        shown(w.changed("client_id", None).await),
        "oauth_client_unknown"
    );
    let mut twice = w.valid();
    twice.push(("client_id", w.client_id.clone()));
    assert_eq!(shown(w.ask(twice).await), "oauth_client_unknown");
    for uri in [
        None,
        Some("https://evil.example.net/cb"),
        Some("https://client.example.com/cb2"),
        Some("https://client.example.com/q?t=2"),
        Some("http://127.0.0.1:53682/other"),
    ] {
        let result = w.changed("redirect_uri", uri).await;
        assert_eq!(shown(result), "oauth_redirect_uri_invalid", "{uri:?}");
    }
    let mut both = w.valid();
    both.retain(|(k, _)| *k != "redirect_uri" && *k != "response_type");
    both.push(("redirect_uri", "https://evil.example.net/cb".into()));
    assert_eq!(shown(w.ask(both).await), "oauth_redirect_uri_invalid");
    assert_eq!(w.count("SELECT count(*) FROM oauth_requests").await, 0);
    w.drop().await;
}

#[tokio::test]
async fn r5_later_checks_redirect_in_order_with_state_and_iss() {
    let w = World::new().await;
    let missing = "response_type is required";
    let url = redirected(w.changed("response_type", None).await);
    assert_eq!(url, redirect_error("invalid_request", missing));
    let url = redirected(w.changed("response_type", Some("token")).await);
    assert_eq!(
        url,
        redirect_error("unsupported_response_type", "response_type must be code")
    );
    let mut all = w.valid();
    all.retain(|(k, _)| *k == "client_id" || *k == "redirect_uri" || *k == "state");
    all.push(("response_type", "token".into()));
    let url = redirected(w.ask(all).await);
    assert!(url.contains("error=unsupported_response_type&"), "{url}");
    let challenge = "code_challenge of 43 to 128 unreserved characters with code_challenge_method S256 is required";
    let expected = redirect_error("invalid_request", challenge);
    for (name, value) in [
        ("code_challenge", None),
        ("code_challenge", Some("A".repeat(42))),
        ("code_challenge", Some("A".repeat(129))),
        ("code_challenge", Some(format!("{}+", "A".repeat(43)))),
        ("code_challenge_method", None),
        ("code_challenge_method", Some("plain".to_string())),
        ("code_challenge_method", Some("s256".to_string())),
    ] {
        let url = redirected(w.changed(name, value.as_deref()).await);
        assert_eq!(url, expected, "{name} {value:?}");
    }
    for value in ["A".repeat(43), "a-._~".repeat(25) + "abc"] {
        assert!(
            w.changed("code_challenge", Some(&value)).await.is_ok(),
            "{value}"
        );
    }
    let mut late = w.valid();
    late.retain(|(k, _)| *k != "code_challenge" && *k != "scope" && *k != "state");
    let url = redirected(w.ask(late).await);
    assert!(url.starts_with(&format!(
        "{CB}?error=invalid_request&error_description=code_challenge"
    )));
    assert!(!url.contains("state="), "{url}");
    let scope = "scope must be a non-empty subset of tools:read and tools:propose";
    for value in [
        None,
        Some(""),
        Some("tools:write"),
        Some("tools:read  tools:propose"),
        Some("tools:read openid"),
    ] {
        let url = redirected(w.changed("scope", value).await);
        assert_eq!(url, redirect_error("invalid_scope", scope), "{value:?}");
    }
    let target = "resource must be this server's MCP endpoint";
    for value in [
        None,
        Some("https://app.example.com/other"),
        Some("https://app.example.com/mcp/"),
        Some(ORIGIN),
    ] {
        let url = redirected(w.changed("resource", value).await);
        assert_eq!(url, redirect_error("invalid_target", target), "{value:?}");
    }
    let url = redirected(w.changed("state", None).await);
    let expected =
        format!("{CB}?error=invalid_request&error_description=state%20is%20required&{ISS}");
    assert_eq!(url, expected);
    w.drop().await;
}

#[tokio::test]
async fn r5_error_redirects_keep_the_registered_query() {
    let w = World::new().await;
    let mut pairs = w.valid();
    pairs.retain(|(k, _)| *k != "redirect_uri" && *k != "scope");
    pairs.push(("redirect_uri", "https://client.example.com/q?t=1".into()));
    let url = redirected(w.ask(pairs).await);
    assert!(
        url.starts_with("https://client.example.com/q?t=1&error=invalid_scope&"),
        "{url}"
    );
    let error = OauthError::new("access_denied", "no");
    let url = error_redirect(CB, &error, None, ORIGIN);
    assert_eq!(
        url,
        format!("{CB}?error=access_denied&error_description=no&{ISS}")
    );
    w.drop().await;
}
