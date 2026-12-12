#![cfg(test)]

use agents::AgentScope;
use authorize_world::{CB, CHALLENGE, ISS, ORIGIN, World};
use config::{OauthIssuer, OauthSettings};
use kernel::{AppError, TenantId};
use oauth::OAUTH_REQUEST_EXPIRED;
use oauth::codes::{CODE_TTL_SECS, chosen_scopes};
use oauth::{Approval, approve, deny};
use sqlx::types::Uuid;

#[path = "support/authorize_world.rs"]
pub mod authorize_world;

const EXPIRED: AppError = AppError::Gone {
    code: OAUTH_REQUEST_EXPIRED,
};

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
        (fields[0].field.as_str(), fields[0].code.as_str()),
        ("scopes", "scopes_invalid")
    );
}
