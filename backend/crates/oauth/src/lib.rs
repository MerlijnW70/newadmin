pub mod authorize;
pub mod clients;
pub mod codes;
pub mod metadata;
pub mod pkce;
pub mod redirect;
pub mod tokens;

use agents::AgentScope;
use db::DbError;
use kernel::AppError;
use kernel::Code;
use serde_json::{Value, json};

pub use authorize::{AuthorizeRejection, StoredRequest, authorize, load_request};
pub use clients::{Client, RegisteredClient, find_client, register};
pub use codes::{Approval, approve, deny};
pub use metadata::{authorization_server, challenge, protected_resource, resource_metadata_url};
pub use tokens::{TokenResponse, exchange, revoke};

pub const OAUTH_UNAVAILABLE: Code = Code::new("oauth_unavailable");
pub const OAUTH_REQUEST_EXPIRED: Code = Code::new("oauth_request_expired");
pub const OAUTH_CLIENT_UNKNOWN: Code = Code::new("oauth_client_unknown");
pub const OAUTH_REDIRECT_URI_INVALID: Code = Code::new("oauth_redirect_uri_invalid");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OauthError {
    pub error: &'static str,
    pub description: &'static str,
}

impl OauthError {
    pub const fn new(error: &'static str, description: &'static str) -> OauthError {
        OauthError { error, description }
    }

    pub fn status(&self) -> u16 {
        if self.error == "invalid_client" {
            401
        } else {
            400
        }
    }

    pub fn to_json(&self) -> Value {
        json!({ "error": self.error, "error_description": self.description })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    Oauth(OauthError),
    App(AppError),
}

impl From<OauthError> for Failure {
    fn from(error: OauthError) -> Failure {
        Failure::Oauth(error)
    }
}

impl From<AppError> for Failure {
    fn from(error: AppError) -> Failure {
        Failure::App(error)
    }
}

impl From<DbError> for Failure {
    fn from(error: DbError) -> Failure {
        Failure::App(error.into())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Params(Vec<(String, String)>);

impl Params {
    pub fn new(pairs: Vec<(String, String)>) -> Params {
        Params(pairs)
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        let mut found = self.0.iter().filter(|(key, _)| key == name);
        match (found.next(), found.next()) {
            (Some((_, value)), None) => Some(value.as_str()),
            _ => None,
        }
    }
}

pub fn parse_scope(text: &str) -> Option<Vec<AgentScope>> {
    let mut scopes = Vec::new();
    for part in text.split(' ') {
        let scope = AgentScope::parse(part)?;
        if !scopes.contains(&scope) {
            scopes.push(scope);
        }
    }
    scopes.sort();
    Some(scopes)
}

pub fn scope_text(scopes: &[AgentScope]) -> String {
    let names: Vec<&str> = scopes.iter().map(AgentScope::as_str).collect();
    names.join(" ")
}

pub fn request_expired() -> AppError {
    AppError::Gone {
        code: OAUTH_REQUEST_EXPIRED,
    }
}

pub fn unavailable() -> AppError {
    AppError::ServiceUnavailable {
        code: OAUTH_UNAVAILABLE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r7_errors_have_their_wire_form_and_status() {
        let error = OauthError::new("invalid_grant", "nope");
        let expected = json!({ "error": "invalid_grant", "error_description": "nope" });
        assert_eq!(error.to_json(), expected);
        assert_eq!(error.status(), 400);
        assert_eq!(OauthError::new("invalid_client", "x").status(), 401);
        assert_eq!(OauthError::new("invalid_request", "x").status(), 400);
        let app = Failure::from(AppError::Forbidden);
        assert_eq!(app, Failure::App(AppError::Forbidden));
        assert_eq!(Failure::from(error.clone()), Failure::Oauth(error));
        let db = Failure::from(DbError::from(sqlx::Error::RowNotFound));
        assert!(matches!(db, Failure::App(AppError::Internal(_))), "{db:?}");
        let expired = request_expired();
        assert_eq!(expired.code(), "oauth_request_expired");
        assert_eq!(expired.status_code(), 410);
        let unavailable = unavailable();
        assert_eq!(unavailable.code(), "oauth_unavailable");
        assert_eq!(unavailable.status_code(), 503);
    }

    #[test]
    fn r5_scopes_are_space_separated_known_names() {
        let both = parse_scope("tools:propose tools:read tools:propose").unwrap();
        assert_eq!(both, [AgentScope::Read, AgentScope::Propose]);
        assert_eq!(scope_text(&both), "tools:read tools:propose");
        assert_eq!(parse_scope("tools:read"), Some(vec![AgentScope::Read]));
        assert_eq!(scope_text(&[]), "");
        for text in [
            "",
            " ",
            "tools:read ",
            "tools:write",
            "tools:read,tools:propose",
        ] {
            assert_eq!(parse_scope(text), None, "{text}");
        }
    }

    #[test]
    fn r5_r7_repeated_or_missing_parameters_are_absent() {
        let pairs = [("a", "1"), ("b", "2"), ("b", "3")];
        let params = Params::new(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        );
        assert_eq!(params.get("a"), Some("1"));
        assert_eq!(params.get("b"), None);
        assert_eq!(params.get("c"), None);
        assert_eq!(Params::default().get("a"), None);
        let codes = [
            OAUTH_REQUEST_EXPIRED,
            OAUTH_CLIENT_UNKNOWN,
            OAUTH_REDIRECT_URI_INVALID,
        ];
        let expected = [
            "oauth_request_expired",
            "oauth_client_unknown",
            "oauth_redirect_uri_invalid",
        ];
        assert_eq!(codes, expected);
    }
}
