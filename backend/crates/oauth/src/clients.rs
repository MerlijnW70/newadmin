use std::net::IpAddr;

use auth::Token;
use db::{Db, DbError};
use kernel::AppResult;
use serde::Serialize;
use serde_json::Value;

use crate::metadata::GRANT_TYPES;
use crate::redirect::parse_redirect;
use crate::{Failure, OauthError};

pub const MAX_CLIENT_NAME_CHARS: usize = 100;
pub const MAX_REDIRECT_URIS: usize = 10;

const INVALID_NAME: OauthError = OauthError::new(
    "invalid_client_metadata",
    "client_name must be 1 to 100 characters",
);
const INVALID_REDIRECTS: OauthError = OauthError::new(
    "invalid_redirect_uri",
    "redirect_uris must be 1 to 10 https or loopback http URIs without a fragment",
);
const INVALID_AUTH_METHOD: OauthError = OauthError::new(
    "invalid_client_metadata",
    "token_endpoint_auth_method must be none",
);
const INVALID_GRANT_TYPES: OauthError = OauthError::new(
    "invalid_client_metadata",
    "grant_types must be a non-empty subset of authorization_code and refresh_token",
);
const INVALID_RESPONSE_TYPES: OauthError = OauthError::new(
    "invalid_client_metadata",
    "response_types must be [\"code\"]",
);
const NOT_AN_OBJECT: OauthError = OauthError::new(
    "invalid_client_metadata",
    "The client metadata must be a JSON object",
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    pub client_id: String,
    pub client_name: String,
    pub redirect_uris: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RegisteredClient {
    pub client_id: String,
    pub client_id_issued_at: i64,
    pub client_name: String,
    pub redirect_uris: Vec<String>,
    pub grant_types: Vec<&'static str>,
    pub response_types: Vec<&'static str>,
    pub token_endpoint_auth_method: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidMetadata {
    pub client_name: String,
    pub redirect_uris: Vec<String>,
    pub grant_types: Vec<&'static str>,
}

fn client_name(value: Option<&Value>) -> Option<String> {
    let name = value?.as_str()?.trim();
    let count = name.chars().count();
    (1..=MAX_CLIENT_NAME_CHARS)
        .contains(&count)
        .then(|| name.to_string())
}

fn redirect_uris(value: Option<&Value>) -> Option<Vec<String>> {
    let uris = value?.as_array()?;
    if !(1..=MAX_REDIRECT_URIS).contains(&uris.len()) {
        return None;
    }
    let mut valid = Vec::new();
    for uri in uris {
        let uri = uri.as_str().filter(|uri| parse_redirect(uri).is_some())?;
        if !valid.iter().any(|known: &String| known == uri) {
            valid.push(uri.to_string());
        }
    }
    Some(valid)
}

fn grant_types(value: Option<&Value>) -> Option<Vec<&'static str>> {
    let Some(value) = value else {
        return Some(GRANT_TYPES.to_vec());
    };
    let asked = value.as_array().filter(|types| !types.is_empty())?;
    let known = asked.iter().all(|kind| {
        kind.as_str()
            .is_some_and(|kind| GRANT_TYPES.contains(&kind))
    });
    let chosen = GRANT_TYPES
        .into_iter()
        .filter(|kind| asked.iter().any(|asked| asked == kind));
    known.then(|| chosen.collect())
}

fn response_types_ok(value: Option<&Value>) -> bool {
    value.is_none_or(|value| *value == serde_json::json!(["code"]))
}

fn auth_method_ok(value: Option<&Value>) -> bool {
    value.is_none_or(|value| value.as_str() == Some("none"))
}

pub fn validate(metadata: &Value) -> Result<ValidMetadata, OauthError> {
    let object = metadata.as_object().ok_or(NOT_AN_OBJECT)?;
    let redirect_uris = redirect_uris(object.get("redirect_uris")).ok_or(INVALID_REDIRECTS)?;
    let client_name = client_name(object.get("client_name")).ok_or(INVALID_NAME)?;
    if !auth_method_ok(object.get("token_endpoint_auth_method")) {
        return Err(INVALID_AUTH_METHOD);
    }
    let grant_types = grant_types(object.get("grant_types")).ok_or(INVALID_GRANT_TYPES)?;
    if !response_types_ok(object.get("response_types")) {
        return Err(INVALID_RESPONSE_TYPES);
    }
    Ok(ValidMetadata {
        client_name,
        redirect_uris,
        grant_types,
    })
}

pub async fn register(db: &Db, metadata: &Value, ip: IpAddr) -> Result<RegisteredClient, Failure> {
    let valid = validate(metadata)?;
    let client_id = Token::generate().encode();
    let mut tx = db.system_tx().await?;
    let issued_at: i64 = sqlx::query_scalar(
        "INSERT INTO oauth_clients (client_id, client_name, redirect_uris, created_ip) \
         VALUES ($1, $2, $3, $4::inet) \
         RETURNING floor(extract(epoch FROM created_at))::bigint",
    )
    .bind(&client_id)
    .bind(&valid.client_name)
    .bind(&valid.redirect_uris)
    .bind(ip.to_string())
    .fetch_one(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(RegisteredClient {
        client_id,
        client_id_issued_at: issued_at,
        client_name: valid.client_name,
        redirect_uris: valid.redirect_uris,
        grant_types: valid.grant_types,
        response_types: vec!["code"],
        token_endpoint_auth_method: "none",
    })
}

pub async fn find_client(db: &Db, client_id: &str) -> AppResult<Option<Client>> {
    let mut tx = db.system_tx().await?;
    let row: Option<(String, Vec<String>)> =
        sqlx::query_as("SELECT client_name, redirect_uris FROM oauth_clients WHERE client_id = $1")
            .bind(client_id)
            .fetch_optional(tx.conn())
            .await
            .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(row.map(|(client_name, redirect_uris)| Client {
        client_id: client_id.to_string(),
        client_name,
        redirect_uris,
    }))
}
