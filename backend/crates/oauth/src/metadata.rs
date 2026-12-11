use agents::SCOPES;
use config::OauthIssuer;
use serde_json::{Value, json};

pub const PROTECTED_RESOURCE_PATH: &str = "/.well-known/oauth-protected-resource";
pub const PROTECTED_RESOURCE_MCP_PATH: &str = "/.well-known/oauth-protected-resource/mcp";
pub const AUTHORIZATION_SERVER_PATH: &str = "/.well-known/oauth-authorization-server";
pub const AUTHORIZE_PATH: &str = "/oauth/authorize";
pub const TOKEN_PATH: &str = "/oauth/token";
pub const REGISTER_PATH: &str = "/oauth/register";
pub const REVOKE_PATH: &str = "/oauth/revoke";
pub const CONSENT_PATH: &str = "/oauth/consent";
pub const GRANT_TYPES: [&str; 2] = ["authorization_code", "refresh_token"];

fn scopes() -> Vec<&'static str> {
    SCOPES.iter().map(|scope| scope.as_str()).collect()
}

pub fn protected_resource(issuer: &OauthIssuer) -> Value {
    json!({
        "resource": issuer.resource,
        "authorization_servers": [issuer.issuer],
        "scopes_supported": scopes(),
        "bearer_methods_supported": ["header"],
    })
}

pub fn authorization_server(issuer: &OauthIssuer) -> Value {
    let origin = &issuer.issuer;
    json!({
        "issuer": origin,
        "authorization_endpoint": format!("{origin}{AUTHORIZE_PATH}"),
        "token_endpoint": format!("{origin}{TOKEN_PATH}"),
        "registration_endpoint": format!("{origin}{REGISTER_PATH}"),
        "revocation_endpoint": format!("{origin}{REVOKE_PATH}"),
        "response_types_supported": ["code"],
        "grant_types_supported": GRANT_TYPES,
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "scopes_supported": scopes(),
        "authorization_response_iss_parameter_supported": true,
    })
}

pub fn resource_metadata_url(issuer: &OauthIssuer) -> String {
    format!("{}{PROTECTED_RESOURCE_MCP_PATH}", issuer.issuer)
}

pub fn challenge(issuer: &OauthIssuer, invalid: bool) -> String {
    let metadata = format!(
        "Bearer resource_metadata=\"{}\"",
        resource_metadata_url(issuer)
    );
    if invalid {
        format!("{metadata}, error=\"invalid_token\"")
    } else {
        metadata
    }
}
