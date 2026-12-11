#![cfg(test)]

use agents::AgentScope;
use config::{OauthIssuer, OauthSettings};
use db::{Db, TestDb};
use kernel::{AppError, TenantId, UserId};
use oauth::authorize::{REQUEST_TTL_SECS, error_redirect};
use oauth::codes::{CODE_TTL_SECS, chosen_scopes};
use oauth::redirect::encode_component;
use oauth::{
    Approval, AuthorizeRejection, OauthError, Params, StoredRequest, approve, authorize, deny,
    load_request, register,
};
use serde_json::json;
use sqlx::types::Uuid;

const CB: &str = "https://client.example.com/cb";
const ORIGIN: &str = "https://app.example.com";
const CHALLENGE: &str = "eU7O5rW4UKOqHRXyzCQ7jH9VrDiq-4cy0kaqrdwPwH8";
const ISS: &str = "iss=https%3A%2F%2Fapp.example.com";
const EXPIRED: AppError = AppError::Gone {
    code: "oauth_request_expired",
};

struct World {
    test: TestDb,
    client_id: String,
    org: TenantId,
    user: UserId,
}

impl World {
    async fn new() -> World {
        let test = TestDb::create().await.unwrap();
        let metadata = json!({
            "client_name": "Fictional Desktop",
            "redirect_uris": [CB, "http://127.0.0.1/cb", "https://client.example.com/q?t=1"],
        });
        let ip = "192.0.2.10".parse().unwrap();
        let client = register(test.db(), &metadata, ip).await.unwrap();
        let sql =
            "INSERT INTO organizations (name, slug) VALUES ('Fictional', 'fictional') RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql)
            .fetch_one(test.db().pool())
            .await
            .unwrap();
        let sql = "INSERT INTO users (email, display_name) VALUES ('ann@example.com', 'Ann') RETURNING id";
        let user: Uuid = sqlx::query_scalar(sql)
            .fetch_one(test.db().pool())
            .await
            .unwrap();
        let sql =
            "INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, 'owner')";
        sqlx::query(sql)
            .bind(org)
            .bind(user)
            .execute(test.db().pool())
            .await
            .unwrap();
        World {
            test,
            client_id: client.client_id,
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
        }
    }

    fn db(&self) -> &Db {
        self.test.db()
    }

    fn valid(&self) -> Vec<(&'static str, String)> {
        vec![
            ("client_id", self.client_id.clone()),
            ("redirect_uri", CB.into()),
            ("response_type", "code".into()),
            ("code_challenge", CHALLENGE.into()),
            ("code_challenge_method", "S256".into()),
            ("scope", "tools:read tools:propose".into()),
            ("resource", format!("{ORIGIN}/mcp")),
            ("state", "st-1".into()),
        ]
    }

    async fn ask(&self, pairs: Vec<(&'static str, String)>) -> Result<String, AuthorizeRejection> {
        let pairs = pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        authorize(self.db(), &OauthIssuer::new(ORIGIN), &Params::new(pairs)).await
    }

    async fn changed(&self, name: &str, value: Option<&str>) -> Result<String, AuthorizeRejection> {
        let mut pairs: Vec<_> = self
            .valid()
            .into_iter()
            .filter(|(k, _)| *k != name)
            .collect();
        if let Some(value) = value {
            let key = self
                .valid()
                .into_iter()
                .find(|(k, _)| *k == name)
                .unwrap()
                .0;
            pairs.push((key, value.to_string()));
        }
        self.ask(pairs).await
    }

    async fn request(&self) -> Uuid {
        let location = self.ask(self.valid()).await.unwrap();
        let id = location
            .strip_prefix(&format!("{ORIGIN}/oauth/consent?request="))
            .unwrap();
        Uuid::parse_str(id).unwrap()
    }

    fn approval(&self) -> Approval {
        Approval {
            user: self.user,
            organization: self.org,
            scopes: None,
            tool_allowlist: None,
        }
    }

    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    async fn drop(self) {
        self.test.drop_db().await.unwrap();
    }
}

fn shown(result: Result<String, AuthorizeRejection>) -> &'static str {
    match result {
        Err(AuthorizeRejection::Shown(AppError::BadRequest { code, .. })) => code,
        other => unreachable!("unexpected {other:?}"),
    }
}

fn redirected(result: Result<String, AuthorizeRejection>) -> String {
    match result {
        Err(AuthorizeRejection::Redirect(url)) => url,
        other => unreachable!("unexpected {other:?}"),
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

#[tokio::test]
async fn r6_approval_creates_an_oauth_grant_and_a_single_use_code() {
    let w = World::new().await;
    let id = w.request().await;
    let settings = OauthSettings::default();
    let issuer = OauthIssuer::new(ORIGIN);
    let url = approve(w.db(), (&issuer, &settings), id, w.approval())
        .await
        .unwrap();
    let prefix = format!("{CB}?code=");
    let rest = url.strip_prefix(&prefix).unwrap();
    let (code, tail) = rest.split_once('&').unwrap();
    assert_eq!(code.len(), 43);
    assert_eq!(tail, format!("state=st-1&{ISS}"));
    let sql = "SELECT kind, name, client_id, resource, scopes, round(extract(epoch FROM expires_at - now()) / 86400)::int \
               FROM agent_grants";
    let row: (
        String,
        String,
        Option<String>,
        Option<String>,
        Vec<String>,
        i32,
    ) = sqlx::query_as(sql).fetch_one(w.db().pool()).await.unwrap();
    let expected = (
        "oauth".to_string(),
        "Fictional Desktop".to_string(),
        Some(w.client_id.clone()),
        Some(format!("{ORIGIN}/mcp")),
        vec!["tools:read".to_string(), "tools:propose".to_string()],
        90,
    );
    assert_eq!(row, expected);
    let sql = "SELECT client_id, redirect_uri, code_challenge, resource, used_at IS NULL, \
               round(extract(epoch FROM expires_at - now()))::int FROM oauth_codes";
    let code_row: (String, String, String, String, bool, i32) =
        sqlx::query_as(sql).fetch_one(w.db().pool()).await.unwrap();
    assert_eq!(
        (code_row.0, code_row.1, code_row.2, code_row.3, code_row.4),
        (
            w.client_id.clone(),
            CB.to_string(),
            CHALLENGE.to_string(),
            format!("{ORIGIN}/mcp"),
            true
        )
    );
    assert!(
        (CODE_TTL_SECS - 5..=CODE_TTL_SECS).contains(&code_row.5),
        "{}",
        code_row.5
    );
    assert_eq!(CODE_TTL_SECS, 60);
    let sql = "SELECT count(*) FROM audit_log WHERE command = 'agents.create_grant' AND outcome = 'ok' \
               AND input -> 'output' ->> 'kind' = 'oauth'";
    assert_eq!(w.count(sql).await, 1);
    assert_eq!(w.count("SELECT count(*) FROM oauth_requests").await, 0);
    let again = approve(w.db(), (&issuer, &settings), id, w.approval()).await;
    assert_eq!(again, Err(EXPIRED));
    w.drop().await;
}

#[tokio::test]
async fn r6_approval_needs_membership_valid_scopes_and_a_live_request() {
    let w = World::new().await;
    let id = w.request().await;
    let settings = OauthSettings {
        grant_ttl_days: 7,
        ..OauthSettings::default()
    };
    let issuer = OauthIssuer::new(ORIGIN);
    let sql = "INSERT INTO organizations (name, slug) VALUES ('Other', 'other') RETURNING id";
    let other: Uuid = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    let outsider = Approval {
        organization: TenantId::from_uuid(other),
        ..w.approval()
    };
    let denied = approve(w.db(), (&issuer, &settings), id, outsider).await;
    assert_eq!(denied, Err(AppError::Forbidden));
    let wrong = Approval {
        scopes: Some(vec!["tools:write".into()]),
        ..w.approval()
    };
    let invalid = approve(w.db(), (&issuer, &settings), id, wrong).await;
    assert!(
        matches!(invalid, Err(AppError::Validation { .. })),
        "{invalid:?}"
    );
    let unknown = Approval {
        tool_allowlist: Some(vec!["clients.drop".into()]),
        ..w.approval()
    };
    let invalid = approve(w.db(), (&issuer, &settings), id, unknown).await;
    assert!(
        matches!(invalid, Err(AppError::Validation { .. })),
        "{invalid:?}"
    );
    let sql =
        "SELECT count(*) FROM audit_log WHERE command = 'agents.create_grant' AND outcome <> 'ok'";
    assert_eq!(w.count(sql).await, 1);
    assert_eq!(w.count("SELECT count(*) FROM oauth_requests").await, 1);
    assert_eq!(w.count("SELECT count(*) FROM agent_grants").await, 0);
    let chosen = Approval {
        scopes: Some(vec!["tools:read".into()]),
        tool_allowlist: Some(vec!["clients.list".into()]),
        ..w.approval()
    };
    approve(w.db(), (&issuer, &settings), id, chosen)
        .await
        .unwrap();
    let sql = "SELECT scopes, tool_allowlist, round(extract(epoch FROM expires_at - now()) / 86400)::int FROM agent_grants";
    let row: (Vec<String>, Option<Vec<String>>, i32) =
        sqlx::query_as(sql).fetch_one(w.db().pool()).await.unwrap();
    assert_eq!(
        row,
        (
            vec!["tools:read".into()],
            Some(vec!["clients.list".into()]),
            7
        )
    );
    let late = w.request().await;
    sqlx::query("UPDATE oauth_requests SET expires_at = now() WHERE id = $1")
        .bind(late)
        .execute(w.db().pool())
        .await
        .unwrap();
    let expired = approve(w.db(), (&issuer, &settings), late, w.approval()).await;
    assert_eq!(expired, Err(EXPIRED));
    assert_eq!(deny(w.db(), &issuer, late).await, Err(EXPIRED));
    w.drop().await;
}

#[tokio::test]
async fn r6_denial_redirects_with_access_denied_and_consumes_the_request() {
    let w = World::new().await;
    let id = w.request().await;
    let url = deny(w.db(), &OauthIssuer::new(ORIGIN), id).await.unwrap();
    let description = "The%20user%20denied%20the%20authorization%20request";
    let expected =
        format!("{CB}?error=access_denied&error_description={description}&state=st-1&{ISS}");
    assert_eq!(url, expected);
    assert_eq!(w.count("SELECT count(*) FROM oauth_requests").await, 0);
    assert_eq!(w.count("SELECT count(*) FROM agent_grants").await, 0);
    w.drop().await;
}

#[test]
fn r6_chosen_scopes_are_a_non_empty_subset_of_the_requested() {
    let both = [AgentScope::Read, AgentScope::Propose];
    assert_eq!(chosen_scopes(&both, None), Ok(both.to_vec()));
    let read = ["tools:read".to_string()];
    assert_eq!(
        chosen_scopes(&both, Some(&read)),
        Ok(vec![AgentScope::Read])
    );
    let propose = ["tools:propose".to_string()];
    assert!(chosen_scopes(&[AgentScope::Read], Some(&propose)).is_err());
    assert!(chosen_scopes(&both, Some(&[])).is_err());
    let unknown = ["tools:write".to_string()];
    let Err(AppError::Validation { fields }) = chosen_scopes(&both, Some(&unknown)) else {
        unreachable!("expected a validation error");
    };
    assert_eq!(
        (fields[0].field.as_str(), fields[0].code),
        ("scopes", "scopes_invalid")
    );
}
