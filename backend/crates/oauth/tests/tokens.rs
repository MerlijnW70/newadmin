#![cfg(test)]

use agents::{AgentToken, resolve, resolve_at};
use config::{OauthIssuer, OauthSettings};
use db::{Db, TestDb};
use kernel::{TenantId, UserId};
use oauth::pkce::{MAX_LEN, METHOD, MIN_LEN, challenge_of, is_pkce_text, verify};
use oauth::tokens::NO_STORE;
use oauth::{Approval, Failure, Params, TokenResponse, approve, authorize, exchange};
use oauth::{register, revoke};
use serde_json::json;
use sqlx::types::Uuid;

const CB: &str = "https://client.example.com/cb";
const ORIGIN: &str = "https://app.example.com";
const RESOURCE: &str = "https://app.example.com/mcp";
const VERIFIER: &str = "dBjftJeZ4CVP-mJ92K9qXJ4ToyrprmY3l5TQqY3n8Hw";
const CHALLENGE: &str = "eU7O5rW4UKOqHRXyzCQ7jH9VrDiq-4cy0kaqrdwPwH8";
const AUTH_CODE: &str = "authorization_code";

type Reply = Result<TokenResponse, Failure>;

struct World {
    test: TestDb,
    client_id: String,
    other_client: String,
    org: TenantId,
    user: UserId,
    settings: OauthSettings,
}

async fn client(db: &Db) -> String {
    let metadata = json!({ "client_name": "Fictional Desktop", "redirect_uris": [CB] });
    let ip = "192.0.2.10".parse().unwrap();
    register(db, &metadata, ip).await.unwrap().client_id
}

fn params(pairs: &[(&str, &str)]) -> Params {
    let owned = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string()));
    Params::new(owned.collect())
}

fn fails(result: Reply, code: &str) {
    match result {
        Err(Failure::Oauth(error)) => assert_eq!(error.error, code),
        other => panic!("expected Err(Failure::Oauth), got {other:?}"),
    }
}

impl World {
    async fn new() -> World {
        let test = TestDb::create().await.unwrap();
        let pool = test.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Fictional', 'fictional') \
                   RETURNING id";
        let org: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO users (email, display_name) VALUES ('ann@example.com', 'Ann') \
                   RETURNING id";
        let user: Uuid = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        let sql = "INSERT INTO memberships (organization_id, user_id, role) \
                   VALUES ($1, $2, 'owner')";
        let insert = sqlx::query(sql).bind(org).bind(user);
        insert.execute(pool).await.unwrap();
        World {
            client_id: client(test.db()).await,
            other_client: client(test.db()).await,
            test,
            org: TenantId::from_uuid(org),
            user: UserId::from_uuid(user),
            settings: OauthSettings::default(),
        }
    }

    fn db(&self) -> &Db {
        self.test.db()
    }

    async fn code(&self) -> String {
        let pairs = [
            ("client_id", self.client_id.as_str()),
            ("redirect_uri", CB),
            ("response_type", "code"),
            ("code_challenge", CHALLENGE),
            ("code_challenge_method", "S256"),
            ("scope", "tools:read"),
            ("resource", RESOURCE),
            ("state", "st-1"),
        ];
        let issuer = OauthIssuer::new(ORIGIN);
        let location = authorize(self.db(), &issuer, &params(&pairs)).await;
        let location = location.unwrap();
        let id = location.rsplit_once('=').unwrap().1.parse().unwrap();
        let approval = Approval {
            user: self.user,
            organization: self.org,
            scopes: None,
            tool_allowlist: None,
        };
        let pair = (&issuer, &self.settings);
        let url = approve(self.db(), pair, id, approval).await.unwrap();
        let rest = url.strip_prefix(&format!("{CB}?code=")).unwrap();
        rest.split_once('&').unwrap().0.to_string()
    }

    async fn post(&self, pairs: &[(&str, &str)]) -> Reply {
        exchange(self.db(), &self.settings, &params(pairs)).await
    }

    async fn redeem(&self, code: &str, verifier: &str) -> Reply {
        let pairs = [
            ("grant_type", AUTH_CODE),
            ("code", code),
            ("client_id", self.client_id.as_str()),
            ("redirect_uri", CB),
            ("code_verifier", verifier),
        ];
        self.post(&pairs).await
    }

    async fn tokens(&self) -> TokenResponse {
        let code = self.code().await;
        self.redeem(&code, VERIFIER).await.unwrap()
    }

    async fn refresh(&self, token: &str, client_id: &str) -> Reply {
        let pairs = [
            ("grant_type", "refresh_token"),
            ("refresh_token", token),
            ("client_id", client_id),
        ];
        self.post(&pairs).await
    }

    async fn revoke(&self, token: &str, client_id: &str) {
        let pairs = [("token", token), ("client_id", client_id)];
        revoke(self.db(), &params(&pairs)).await.unwrap();
    }

    async fn works(&self, access: &str) -> bool {
        let token = AgentToken::parse(access).unwrap();
        resolve_at(self.db(), &token, Some(RESOURCE)).await.is_ok()
    }

    async fn run(&self, sql: &str) {
        sqlx::query(sql).execute(self.db().pool()).await.unwrap();
    }

    async fn count(&self, sql: &str) -> i64 {
        let query = sqlx::query_scalar(sql);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn drop(self) {
        self.test.drop_db().await.unwrap();
    }
}

#[test]
fn r7_pkce_is_s256_over_unreserved_verifiers() {
    assert_eq!(challenge_of(VERIFIER), CHALLENGE);
    assert!(verify(VERIFIER, CHALLENGE));
    assert!(!verify(VERIFIER, &CHALLENGE.replace('e', "f")));
    assert!(!verify(&VERIFIER.replace('d', "e"), CHALLENGE));
    let short = VERIFIER.get(..42).unwrap();
    assert!(!verify(short, &challenge_of(short)));
    assert_eq!((MIN_LEN, MAX_LEN, METHOD), (43, 128, "S256"));
    for text in ["A".repeat(43), "a-._~".repeat(25) + "xyz", "Z".repeat(128)] {
        assert!(is_pkce_text(&text), "{text}");
    }
    let base = "A".repeat(42);
    let refused = [
        base.clone(),
        "A".repeat(129),
        base.clone() + "+",
        base.clone() + "/",
        base + "é",
    ];
    for text in refused {
        assert!(!is_pkce_text(&text), "{text}");
    }
    assert_eq!(NO_STORE, "no-store");
}

#[tokio::test]
async fn r7_a_code_exchanges_for_an_access_and_a_refresh_token() {
    let w = World::new().await;
    let tokens = w.tokens().await;
    assert_eq!((tokens.token_type, tokens.expires_in), ("Bearer", 3600));
    assert_eq!(tokens.scope, "tools:read");
    assert!(tokens.access_token.starts_with("agt_"));
    assert!(tokens.refresh_token.starts_with("agt_"));
    assert_ne!(tokens.access_token, tokens.refresh_token);
    assert!(w.works(&tokens.access_token).await);
    assert!(!w.works(&tokens.refresh_token).await);
    let access = AgentToken::parse(&tokens.access_token).unwrap();
    assert!(resolve(w.db(), &access).await.is_err());
    let elsewhere = Some("https://other.example.com/mcp");
    assert!(resolve_at(w.db(), &access, elsewhere).await.is_err());
    let ttl = |kind: &str| {
        format!(
            "SELECT round(extract(epoch FROM expires_at - now()))::bigint FROM agent_tokens \
             WHERE kind = '{kind}' AND parent_hash IS NULL \
             AND code_hash = (SELECT code_hash FROM oauth_codes)"
        )
    };
    let access = w.count(&ttl("access")).await;
    assert!((3595..=3600).contains(&access), "{access}");
    let refresh = w.count(&ttl("refresh")).await;
    assert!(
        (30 * 86400 - 5..=30 * 86400).contains(&refresh),
        "{refresh}"
    );
    let used = "SELECT count(*) FROM oauth_codes WHERE used_at IS NOT NULL";
    assert_eq!(w.count(used).await, 1);
    w.drop().await;
}

#[tokio::test]
async fn r7_lifetimes_follow_the_settings_and_refresh_stops_at_the_grant() {
    let mut w = World::new().await;
    w.settings = OauthSettings {
        access_ttl_secs: 300,
        refresh_ttl_days: 30,
        grant_ttl_days: 2,
    };
    let tokens = w.tokens().await;
    assert_eq!(tokens.expires_in, 300);
    let capped = "SELECT count(*) FROM agent_tokens t JOIN agent_grants g ON g.id = t.grant_id \
                  WHERE t.kind = 'refresh' AND t.expires_at = g.expires_at";
    assert_eq!(w.count(capped).await, 1);
    w.settings.refresh_ttl_days = 1;
    let client_id = w.client_id.clone();
    let next = w.refresh(&tokens.refresh_token, &client_id).await.unwrap();
    assert_eq!(next.expires_in, 300);
    let sql = "SELECT round(extract(epoch FROM expires_at - now()))::bigint FROM agent_tokens \
               WHERE kind = 'refresh' AND revoked_at IS NULL";
    let left = w.count(sql).await;
    assert!((86395..=86400).contains(&left), "{left}");
    w.drop().await;
}

#[tokio::test]
async fn r7_requests_need_their_parameters_a_known_client_and_grant_type() {
    let w = World::new().await;
    let code = w.code().await;
    let full = [
        ("grant_type", AUTH_CODE),
        ("code", code.as_str()),
        ("client_id", w.client_id.as_str()),
        ("redirect_uri", CB),
        ("code_verifier", VERIFIER),
    ];
    for skip in 0..full.len() {
        let mut pairs = full.to_vec();
        pairs.remove(skip);
        fails(w.post(&pairs).await, "invalid_request");
    }
    let mut twice = full.to_vec();
    twice.push(("code", "other"));
    fails(w.post(&twice).await, "invalid_request");
    let mut other = full.to_vec();
    other[0] = ("grant_type", "client_credentials");
    fails(w.post(&other).await, "unsupported_grant_type");
    let mut unknown = full.to_vec();
    unknown[2] = ("client_id", "unknown-client");
    fails(w.post(&unknown).await, "invalid_client");
    let refresh = [("grant_type", "refresh_token"), ("client_id", &w.client_id)];
    fails(w.post(&refresh).await, "invalid_request");
    let nobody = [("grant_type", "refresh_token"), ("refresh_token", "agt_x")];
    fails(w.post(&nobody).await, "invalid_request");
    fails(w.refresh("agt_x", "unknown-client").await, "invalid_client");
    let open = "SELECT count(*) FROM oauth_codes WHERE used_at IS NULL";
    assert_eq!(w.count(open).await, 1);
    w.redeem(&code, VERIFIER).await.unwrap();
    w.drop().await;
}

#[tokio::test]
async fn r7_e1_a_code_needs_its_verifier_client_and_redirect() {
    let w = World::new().await;
    let code = w.code().await;
    fails(w.redeem(&code, &"A".repeat(43)).await, "invalid_grant");
    fails(
        w.redeem(&code, VERIFIER.get(..42).unwrap()).await,
        "invalid_grant",
    );
    let mut pairs = [
        ("grant_type", AUTH_CODE),
        ("code", code.as_str()),
        ("client_id", w.other_client.as_str()),
        ("redirect_uri", CB),
        ("code_verifier", VERIFIER),
    ];
    fails(w.post(&pairs).await, "invalid_grant");
    pairs[2] = ("client_id", w.client_id.as_str());
    pairs[3] = ("redirect_uri", "https://client.example.com/cb2");
    fails(w.post(&pairs).await, "invalid_grant");
    fails(w.redeem("not-a-code", VERIFIER).await, "invalid_grant");
    fails(w.redeem(&"A".repeat(43), VERIFIER).await, "invalid_grant");
    assert_eq!(w.count("SELECT count(*) FROM agent_tokens").await, 0);
    assert!(w.redeem(&code, VERIFIER).await.is_ok());
    w.drop().await;
}

#[tokio::test]
async fn r7_an_expired_code_or_a_revoked_grant_is_invalid() {
    let w = World::new().await;
    let code = w.code().await;
    w.run("UPDATE oauth_codes SET expires_at = now()").await;
    fails(w.redeem(&code, VERIFIER).await, "invalid_grant");
    let fresh = w.code().await;
    w.run("UPDATE agent_grants SET revoked_at = now()").await;
    fails(w.redeem(&fresh, VERIFIER).await, "invalid_grant");
    assert_eq!(w.count("SELECT count(*) FROM agent_tokens").await, 0);
    w.drop().await;
}

#[tokio::test]
async fn r7_a_reused_code_revokes_every_token_minted_from_it() {
    let w = World::new().await;
    let code = w.code().await;
    let first = w.redeem(&code, VERIFIER).await.unwrap();
    let rotated = w.refresh(&first.refresh_token, &w.client_id).await.unwrap();
    let other = w.tokens().await;
    assert!(w.works(&rotated.access_token).await);
    fails(w.redeem(&code, VERIFIER).await, "invalid_grant");
    assert!(!w.works(&first.access_token).await);
    assert!(!w.works(&rotated.access_token).await);
    let reply = w.refresh(&rotated.refresh_token, &w.client_id).await;
    fails(reply, "invalid_grant");
    assert!(w.works(&other.access_token).await);
    w.drop().await;
}

#[tokio::test]
async fn r7_refresh_rotates_the_pair() {
    let w = World::new().await;
    let first = w.tokens().await;
    let second = w.refresh(&first.refresh_token, &w.client_id).await.unwrap();
    assert_eq!((second.token_type, second.expires_in), ("Bearer", 3600));
    assert_eq!(second.scope, "tools:read");
    assert_ne!(second.refresh_token, first.refresh_token);
    assert!(w.works(&second.access_token).await);
    let linked = "SELECT count(*) FROM agent_tokens t \
                  JOIN agent_tokens p ON p.token_hash = t.parent_hash \
                  WHERE p.kind = 'refresh' AND p.revoked_at IS NOT NULL \
                  AND t.code_hash = p.code_hash";
    assert_eq!(w.count(linked).await, 2);
    let third = w
        .refresh(&second.refresh_token, &w.client_id)
        .await
        .unwrap();
    assert!(w.works(&third.access_token).await);
    let other = w.refresh(&third.refresh_token, &w.other_client).await;
    fails(other, "invalid_grant");
    assert!(w.refresh(&third.refresh_token, &w.client_id).await.is_ok());
    fails(
        w.refresh(&first.access_token, &w.client_id).await,
        "invalid_grant",
    );
    fails(w.refresh("agt_nope", &w.client_id).await, "invalid_grant");
    let unknown = AgentToken::generate().encode();
    fails(w.refresh(&unknown, &w.client_id).await, "invalid_grant");
    w.drop().await;
}

#[tokio::test]
async fn r7_a_reused_refresh_token_revokes_the_whole_grant() {
    let w = World::new().await;
    let first = w.tokens().await;
    let second = w.refresh(&first.refresh_token, &w.client_id).await.unwrap();
    fails(
        w.refresh(&first.refresh_token, &w.client_id).await,
        "invalid_grant",
    );
    let revoked = "SELECT count(*) FROM agent_grants WHERE revoked_at IS NOT NULL";
    assert_eq!(w.count(revoked).await, 1);
    let open = "SELECT count(*) FROM agent_tokens WHERE revoked_at IS NULL";
    assert_eq!(w.count(open).await, 0);
    assert!(!w.works(&second.access_token).await);
    fails(
        w.refresh(&second.refresh_token, &w.client_id).await,
        "invalid_grant",
    );
    w.drop().await;
}

#[tokio::test]
async fn r7_expired_or_revoked_refresh_tokens_fail_without_revoking_the_grant() {
    let w = World::new().await;
    let first = w.tokens().await;
    w.run("UPDATE agent_tokens SET expires_at = now() WHERE kind = 'refresh'")
        .await;
    fails(
        w.refresh(&first.refresh_token, &w.client_id).await,
        "invalid_grant",
    );
    let second = w.tokens().await;
    w.revoke(&second.refresh_token, &w.client_id).await;
    fails(
        w.refresh(&second.refresh_token, &w.client_id).await,
        "invalid_grant",
    );
    let revoked = "SELECT count(*) FROM agent_grants WHERE revoked_at IS NOT NULL";
    assert_eq!(w.count(revoked).await, 0);
    let third = w.tokens().await;
    w.run("UPDATE agent_grants SET expires_at = now()").await;
    fails(
        w.refresh(&third.refresh_token, &w.client_id).await,
        "invalid_grant",
    );
    w.drop().await;
}

#[tokio::test]
async fn r8_revocation_ends_tokens_of_the_client_only() {
    let w = World::new().await;
    let first = w.tokens().await;
    w.revoke(&first.access_token, &w.other_client).await;
    assert!(w.works(&first.access_token).await);
    w.revoke(&first.access_token, &w.client_id).await;
    assert!(!w.works(&first.access_token).await);
    let next = w.refresh(&first.refresh_token, &w.client_id).await.unwrap();
    let second = w.tokens().await;
    w.revoke(&next.refresh_token, &w.client_id).await;
    assert!(!w.works(&next.access_token).await);
    assert!(w.works(&second.access_token).await);
    fails(
        w.refresh(&next.refresh_token, &w.client_id).await,
        "invalid_grant",
    );
    w.revoke("agt_unknown", &w.client_id).await;
    w.revoke(&AgentToken::generate().encode(), &w.client_id)
        .await;
    let lone = [("token", second.access_token.as_str())];
    revoke(w.db(), &params(&lone)).await.unwrap();
    let lone = [("client_id", w.client_id.as_str())];
    revoke(w.db(), &params(&lone)).await.unwrap();
    assert!(w.works(&second.access_token).await);
    let sql = "SELECT count(*) FROM agent_grants WHERE revoked_at IS NOT NULL";
    assert_eq!(w.count(sql).await, 0);
    w.drop().await;
}

#[tokio::test]
async fn r2_oauth_grants_carry_the_full_client_name_and_their_audience() {
    let mut w = World::new().await;
    let metadata = json!({ "client_name": "n".repeat(100), "redirect_uris": [CB] });
    let ip = "192.0.2.10".parse().unwrap();
    w.client_id = register(w.db(), &metadata, ip).await.unwrap().client_id;
    w.tokens().await;
    let length = "SELECT char_length(name)::bigint FROM agent_grants";
    assert_eq!(w.count(length).await, 100);
    let insert = |kind: &str, name_len: i32, audience: bool| {
        let sql = "INSERT INTO agent_grants \
                   (tenant_id, user_id, kind, name, scopes, expires_at, client_id, resource) \
                   VALUES ($1, $2, $3, repeat('n', $4), ARRAY['tools:read'], \
                   now() + interval '1 day', $5, $6)";
        let audience = audience.then_some("x");
        let query = sqlx::query(sql)
            .bind(w.org.as_uuid())
            .bind(w.user.as_uuid());
        query
            .bind(kind.to_string())
            .bind(name_len)
            .bind(audience)
            .bind(audience)
    };
    let pool = w.db().pool();
    assert!(insert("personal", 60, false).execute(pool).await.is_ok());
    assert!(insert("personal", 61, false).execute(pool).await.is_err());
    assert!(insert("personal", 10, true).execute(pool).await.is_err());
    assert!(insert("oauth", 101, true).execute(pool).await.is_err());
    assert!(insert("oauth", 10, false).execute(pool).await.is_err());
    w.drop().await;
}
