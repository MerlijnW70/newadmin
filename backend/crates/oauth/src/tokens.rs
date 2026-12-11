use agents::AgentToken;
use auth::Token;
use config::OauthSettings;
use db::{Db, DbError};
use kernel::{AppError, AppResult};
use serde::Serialize;
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::clients::find_client;
use crate::{Failure, OauthError, Params, pkce};

pub const NO_STORE: &str = "no-store";

const MISSING: OauthError = OauthError::new("invalid_request", "A required parameter is missing");
const UNSUPPORTED: OauthError = OauthError::new(
    "unsupported_grant_type",
    "grant_type must be authorization_code or refresh_token",
);
const UNKNOWN_CLIENT: OauthError = OauthError::new("invalid_client", "Unknown client_id");
const INVALID_GRANT: OauthError = OauthError::new(
    "invalid_grant",
    "The grant is invalid, expired, revoked or was issued to another client",
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TokenResponse {
    pub access_token: String,
    pub token_type: &'static str,
    pub expires_in: u32,
    pub refresh_token: String,
    pub scope: String,
}

type CodeRow = (String, Uuid, String, String, bool, bool);
type RefreshRow = (
    Option<String>,
    Uuid,
    Option<Vec<u8>>,
    bool,
    bool,
    bool,
    bool,
);

fn required<'a>(params: &'a Params, name: &str) -> Result<&'a str, OauthError> {
    params.get(name).ok_or(MISSING)
}

pub async fn exchange(
    db: &Db,
    settings: &OauthSettings,
    params: &Params,
) -> Result<TokenResponse, Failure> {
    let grant_type = required(params, "grant_type")?;
    if !["authorization_code", "refresh_token"].contains(&grant_type) {
        return Err(UNSUPPORTED.into());
    }
    let client_id = required(params, "client_id")?;
    if grant_type == "authorization_code" {
        let code = required(params, "code")?;
        let redirect_uri = required(params, "redirect_uri")?;
        let verifier = required(params, "code_verifier")?;
        known_client(db, client_id).await?;
        let exchange = CodeExchange {
            code,
            client_id,
            redirect_uri,
            verifier,
        };
        redeem(db, settings, exchange).await
    } else {
        let token = required(params, "refresh_token")?;
        known_client(db, client_id).await?;
        refresh(db, settings, token, client_id).await
    }
}

async fn known_client(db: &Db, client_id: &str) -> Result<(), Failure> {
    match find_client(db, client_id).await? {
        Some(_) => Ok(()),
        None => Err(UNKNOWN_CLIENT.into()),
    }
}

struct CodeExchange<'a> {
    code: &'a str,
    client_id: &'a str,
    redirect_uri: &'a str,
    verifier: &'a str,
}

async fn redeem(
    db: &Db,
    settings: &OauthSettings,
    exchange: CodeExchange<'_>,
) -> Result<TokenResponse, Failure> {
    let hash = Token::decode(exchange.code)
        .ok_or(INVALID_GRANT)?
        .hash()
        .to_vec();
    let mut tx = db.system_tx().await?;
    let row: Option<CodeRow> = sqlx::query_as(
        "SELECT client_id, grant_id, redirect_uri, code_challenge, used_at IS NOT NULL, \
                expires_at > now() \
         FROM oauth_codes WHERE code_hash = $1 FOR UPDATE",
    )
    .bind(&hash)
    .fetch_optional(tx.conn())
    .await
    .map_err(DbError::from)?;
    let (client_id, grant, redirect_uri, challenge, used, live) = row.ok_or(INVALID_GRANT)?;
    if used {
        sqlx::query(
            "UPDATE agent_tokens SET revoked_at = coalesce(revoked_at, now()) \
             WHERE code_hash = $1",
        )
        .bind(&hash)
        .execute(tx.conn())
        .await
        .map_err(DbError::from)?;
        tx.commit().await?;
        return Err(INVALID_GRANT.into());
    }
    let matches = client_id == exchange.client_id && redirect_uri == exchange.redirect_uri;
    if !live || !matches || !pkce::verify(exchange.verifier, &challenge) {
        return Err(INVALID_GRANT.into());
    }
    sqlx::query("UPDATE oauth_codes SET used_at = now() WHERE code_hash = $1")
        .bind(&hash)
        .execute(tx.conn())
        .await
        .map_err(DbError::from)?;
    let minted = mint(tx.conn(), settings, grant, (None, Some(hash.as_slice()))).await?;
    tx.commit().await?;
    Ok(minted)
}

async fn refresh(
    db: &Db,
    settings: &OauthSettings,
    token: &str,
    client_id: &str,
) -> Result<TokenResponse, Failure> {
    let hash = AgentToken::parse(token)
        .ok_or(INVALID_GRANT)?
        .hash()
        .to_vec();
    let mut tx = db.system_tx().await?;
    let row: Option<RefreshRow> = sqlx::query_as(
        "SELECT g.client_id, g.id, t.code_hash, t.revoked_at IS NULL, t.expires_at > now(), \
                g.revoked_at IS NULL AND g.expires_at > now(), \
                EXISTS (SELECT 1 FROM agent_tokens c WHERE c.parent_hash = t.token_hash) \
         FROM agent_tokens t JOIN agent_grants g ON g.id = t.grant_id \
         WHERE t.token_hash = $1 AND t.kind = 'refresh' FOR UPDATE OF t",
    )
    .bind(&hash)
    .fetch_optional(tx.conn())
    .await
    .map_err(DbError::from)?;
    let (owner, grant, code, active, live, grant_live, rotated) = row.ok_or(INVALID_GRANT)?;
    if owner.as_deref() != Some(client_id) {
        return Err(INVALID_GRANT.into());
    }
    if rotated {
        revoke_grant(tx.conn(), grant).await?;
        tx.commit().await?;
        return Err(INVALID_GRANT.into());
    }
    if !(active && live && grant_live) {
        return Err(INVALID_GRANT.into());
    }
    sqlx::query("UPDATE agent_tokens SET revoked_at = now() WHERE token_hash = $1")
        .bind(&hash)
        .execute(tx.conn())
        .await
        .map_err(DbError::from)?;
    let links = (Some(hash.as_slice()), code.as_deref());
    let minted = mint(tx.conn(), settings, grant, links).await?;
    tx.commit().await?;
    Ok(minted)
}

async fn revoke_grant(conn: &mut PgConnection, grant: Uuid) -> AppResult<()> {
    sqlx::query(
        "UPDATE agent_tokens SET revoked_at = coalesce(revoked_at, now()) WHERE grant_id = $1",
    )
    .bind(grant)
    .execute(&mut *conn)
    .await
    .map_err(DbError::from)?;
    sqlx::query("UPDATE agent_grants SET revoked_at = coalesce(revoked_at, now()) WHERE id = $1")
        .bind(grant)
        .execute(conn)
        .await
        .map_err(DbError::from)?;
    Ok(())
}

async fn mint(
    conn: &mut PgConnection,
    settings: &OauthSettings,
    grant: Uuid,
    (parent, code): (Option<&[u8]>, Option<&[u8]>),
) -> Result<TokenResponse, Failure> {
    let (access, refresh) = (AgentToken::generate(), AgentToken::generate());
    let days =
        i32::try_from(settings.refresh_ttl_days).map_err(|e| AppError::Internal(e.to_string()))?;
    let scopes: Vec<String> = sqlx::query_scalar(
        "WITH g AS (SELECT id, scopes, expires_at FROM agent_grants \
                    WHERE id = $1 AND revoked_at IS NULL AND expires_at > now()), \
              minted AS ( \
             INSERT INTO agent_tokens (token_hash, grant_id, kind, expires_at, parent_hash, code_hash) \
             SELECT $2, id, 'access', now() + make_interval(secs => $4), $6, $7 FROM g \
             UNION ALL \
             SELECT $3, id, 'refresh', least(now() + make_interval(days => $5), expires_at), $6, $7 \
             FROM g) \
         SELECT scopes FROM g",
    )
    .bind(grant)
    .bind(access.hash().as_slice())
    .bind(refresh.hash().as_slice())
    .bind(f64::from(settings.access_ttl_secs))
    .bind(days)
    .bind(parent)
    .bind(code)
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?
    .ok_or(INVALID_GRANT)?;
    Ok(TokenResponse {
        access_token: access.encode(),
        token_type: "Bearer",
        expires_in: settings.access_ttl_secs,
        refresh_token: refresh.encode(),
        scope: scopes.join(" "),
    })
}

pub async fn revoke(db: &Db, params: &Params) -> AppResult<()> {
    let (Some(token), Some(client_id)) = (params.get("token"), params.get("client_id")) else {
        return Ok(());
    };
    let Some(token) = AgentToken::parse(token) else {
        return Ok(());
    };
    let hash = token.hash().to_vec();
    let mut tx = db.system_tx().await?;
    sqlx::query(
        "WITH found AS ( \
             SELECT t.kind, t.grant_id FROM agent_tokens t \
             JOIN agent_grants g ON g.id = t.grant_id \
             WHERE t.token_hash = $1 AND g.client_id = $2) \
         UPDATE agent_tokens a SET revoked_at = coalesce(a.revoked_at, now()) FROM found f \
         WHERE a.token_hash = $1 \
            OR (f.kind = 'refresh' AND a.grant_id = f.grant_id AND a.kind = 'access')",
    )
    .bind(&hash)
    .bind(client_id)
    .execute(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(())
}
