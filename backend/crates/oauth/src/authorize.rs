use agents::AgentScope;
use config::OauthIssuer;
use db::{Db, DbError};
use kernel::Code;
use kernel::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sqlx::types::Uuid;

use crate::clients::find_client;
use crate::metadata::CONSENT_PATH;
use crate::pkce::{METHOD, is_pkce_text};
use crate::redirect::{redirect_allowed, with_params};
use crate::{OAUTH_CLIENT_UNKNOWN, OAUTH_REDIRECT_URI_INVALID, OauthError, Params, parse_scope};

pub const REQUEST_TTL_SECS: i32 = 600;

const MISSING_RESPONSE_TYPE: OauthError =
    OauthError::new("invalid_request", "response_type is required");
const WRONG_RESPONSE_TYPE: OauthError =
    OauthError::new("unsupported_response_type", "response_type must be code");
const BAD_CHALLENGE: OauthError = OauthError::new(
    "invalid_request",
    "code_challenge of 43 to 128 unreserved characters with code_challenge_method S256 is required",
);
const BAD_SCOPE: OauthError = OauthError::new(
    "invalid_scope",
    "scope must be a non-empty subset of tools:read and tools:propose",
);
const BAD_RESOURCE: OauthError = OauthError::new(
    "invalid_target",
    "resource must be this server's MCP endpoint",
);
const MISSING_STATE: OauthError = OauthError::new("invalid_request", "state is required");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredRequest {
    pub client_id: String,
    pub redirect_uri: String,
    pub scopes: Vec<AgentScope>,
    pub state: String,
    pub code_challenge: String,
    pub resource: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AuthorizeRejection {
    Shown(AppError),
    Redirect(String),
}

fn shown(code: Code, message: &str) -> AuthorizeRejection {
    AuthorizeRejection::Shown(AppError::BadRequest {
        code,
        message: message.into(),
    })
}

pub fn error_redirect(
    redirect_uri: &str,
    error: &OauthError,
    state: Option<&str>,
    issuer: &str,
) -> String {
    let mut params = vec![
        ("error", error.error),
        ("error_description", error.description),
    ];
    if let Some(state) = state {
        params.push(("state", state));
    }
    params.push(("iss", issuer));
    with_params(redirect_uri, &params)
}

struct Checked<'a> {
    scopes: Vec<AgentScope>,
    state: &'a str,
    challenge: &'a str,
}

fn check<'a>(params: &'a Params, resource: &str) -> Result<Checked<'a>, OauthError> {
    match params.get("response_type") {
        None => return Err(MISSING_RESPONSE_TYPE),
        Some("code") => {}
        Some(_) => return Err(WRONG_RESPONSE_TYPE),
    }
    let challenge = params
        .get("code_challenge")
        .filter(|challenge| is_pkce_text(challenge))
        .filter(|_| params.get("code_challenge_method") == Some(METHOD))
        .ok_or(BAD_CHALLENGE)?;
    let scopes = params.get("scope").and_then(parse_scope).ok_or(BAD_SCOPE)?;
    if params.get("resource") != Some(resource) {
        return Err(BAD_RESOURCE);
    }
    let state = params.get("state").ok_or(MISSING_STATE)?;
    Ok(Checked {
        scopes,
        state,
        challenge,
    })
}

pub async fn authorize(
    db: &Db,
    issuer: &OauthIssuer,
    params: &Params,
) -> Result<String, AuthorizeRejection> {
    let found = match params.get("client_id") {
        Some(client_id) => find_client(db, client_id)
            .await
            .map_err(AuthorizeRejection::Shown)?,
        None => None,
    };
    let client = found.ok_or_else(|| shown(OAUTH_CLIENT_UNKNOWN, "Unknown OAuth client"))?;
    let redirect_uri = params
        .get("redirect_uri")
        .filter(|uri| redirect_allowed(&client.redirect_uris, uri))
        .ok_or_else(|| {
            shown(
                OAUTH_REDIRECT_URI_INVALID,
                "The redirect URI is not registered for this client",
            )
        })?;
    let checked = match check(params, &issuer.resource) {
        Ok(checked) => checked,
        Err(error) => {
            let url = error_redirect(redirect_uri, &error, params.get("state"), &issuer.issuer);
            return Err(AuthorizeRejection::Redirect(url));
        }
    };
    let request = StoredRequest {
        client_id: client.client_id,
        redirect_uri: redirect_uri.to_string(),
        scopes: checked.scopes,
        state: checked.state.to_string(),
        code_challenge: checked.challenge.to_string(),
        resource: issuer.resource.clone(),
    };
    let id = store(db, &request)
        .await
        .map_err(AuthorizeRejection::Shown)?;
    Ok(format!("{}{CONSENT_PATH}?request={id}", issuer.issuer))
}

async fn store(db: &Db, request: &StoredRequest) -> AppResult<Uuid> {
    let params = serde_json::to_value(request).map_err(|e| AppError::Internal(e.to_string()))?;
    let mut tx = db.system_tx().await?;
    let id = sqlx::query_scalar(
        "INSERT INTO oauth_requests (params, expires_at) \
         VALUES ($1, now() + make_interval(secs => $2)) RETURNING id",
    )
    .bind(params)
    .bind(f64::from(REQUEST_TTL_SECS))
    .fetch_one(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(id)
}

pub fn parse_stored(params: serde_json::Value) -> AppResult<StoredRequest> {
    serde_json::from_value(params).map_err(|e| AppError::Internal(e.to_string()))
}

pub async fn load_request(db: &Db, id: Uuid) -> AppResult<Option<StoredRequest>> {
    let mut tx = db.system_tx().await?;
    let params: Option<serde_json::Value> = sqlx::query_scalar(
        "SELECT params FROM oauth_requests WHERE id = $1 AND expires_at > now()",
    )
    .bind(id)
    .fetch_optional(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    params.map(parse_stored).transpose()
}
