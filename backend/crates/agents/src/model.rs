use kernel::Code;
use kernel::{AppError, AppResult, MembershipRole, UserId};
use serde::{Deserialize, Serialize};
use sqlx::types::Uuid;
use utoipa::ToSchema;

pub const MAX_NAME_CHARS: usize = 60;
pub const MIN_EXPIRY_DAYS: i32 = 1;
pub const MAX_EXPIRY_DAYS: i32 = 90;
pub const MAX_ACTIVE_GRANTS: i64 = 25;
pub const AGENT_TOKEN_INVALID: Code = Code::new("agent_token_invalid");
pub const GRANT_LIMIT: Code = Code::new("grant_limit");

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema)]
pub enum AgentScope {
    #[serde(rename = "tools:read")]
    Read,
    #[serde(rename = "tools:propose")]
    Propose,
}

pub const SCOPES: [AgentScope; 2] = [AgentScope::Read, AgentScope::Propose];

impl AgentScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            AgentScope::Read => "tools:read",
            AgentScope::Propose => "tools:propose",
        }
    }

    pub fn parse(text: &str) -> Option<AgentScope> {
        SCOPES.into_iter().find(|scope| scope.as_str() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum GrantKind {
    Personal,
    Oauth,
}

impl GrantKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            GrantKind::Personal => "personal",
            GrantKind::Oauth => "oauth",
        }
    }

    pub fn parse(text: &str) -> AppResult<GrantKind> {
        [GrantKind::Personal, GrantKind::Oauth]
            .into_iter()
            .find(|kind| kind.as_str() == text)
            .ok_or_else(|| AppError::Internal(format!("unknown grant kind {text}")))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct GrantView {
    pub id: Uuid,
    pub kind: GrantKind,
    pub name: String,
    pub scopes: Vec<AgentScope>,
    pub tool_allowlist: Option<Vec<String>>,
    pub user_id: UserId,
    #[schema(format = DateTime)]
    pub created_at: String,
    #[schema(format = DateTime)]
    pub expires_at: String,
    #[schema(format = DateTime)]
    pub revoked_at: Option<String>,
    #[schema(format = DateTime)]
    pub last_used_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Viewer {
    pub user: UserId,
    pub role: MembershipRole,
}

pub(crate) fn stored_scopes(texts: &[String]) -> AppResult<Vec<AgentScope>> {
    texts
        .iter()
        .map(|text| {
            AgentScope::parse(text)
                .ok_or_else(|| AppError::Internal(format!("unknown stored scope {text}")))
        })
        .collect()
}

pub(crate) fn token_invalid() -> AppError {
    AppError::Unauthenticated {
        code: AGENT_TOKEN_INVALID,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scopes_have_their_strings_and_parse_back() {
        assert_eq!(AgentScope::Read.as_str(), "tools:read");
        assert_eq!(AgentScope::Propose.as_str(), "tools:propose");
        for scope in SCOPES {
            assert_eq!(AgentScope::parse(scope.as_str()), Some(scope));
            assert_eq!(serde_json::to_value(scope).unwrap(), json!(scope.as_str()));
        }
        assert_eq!(AgentScope::parse("tools:write"), None);
        assert_eq!(AgentScope::parse("TOOLS:READ"), None);
        assert_eq!(AgentScope::parse(""), None);
    }

    #[test]
    fn kinds_have_their_strings_and_parse_back() {
        assert_eq!(GrantKind::parse("personal"), Ok(GrantKind::Personal));
        assert_eq!(GrantKind::parse("oauth"), Ok(GrantKind::Oauth));
        assert_eq!(
            serde_json::to_value(GrantKind::Oauth).unwrap(),
            json!("oauth")
        );
        assert!(matches!(
            GrantKind::parse("bot"),
            Err(AppError::Internal(_))
        ));
    }

    #[test]
    fn stored_scopes_parse_or_fail_internally() {
        let texts = ["tools:propose".to_string(), "tools:read".to_string()];
        assert_eq!(
            stored_scopes(&texts),
            Ok(vec![AgentScope::Propose, AgentScope::Read])
        );
        let bad = ["tools:read".to_string(), "x".to_string()];
        assert!(matches!(stored_scopes(&bad), Err(AppError::Internal(_))));
    }

    #[test]
    fn limits_and_codes_are_fixed() {
        assert_eq!(MAX_NAME_CHARS, 60);
        assert_eq!((MIN_EXPIRY_DAYS, MAX_EXPIRY_DAYS), (1, 90));
        assert_eq!(MAX_ACTIVE_GRANTS, 25);
        assert_eq!(
            token_invalid(),
            AppError::Unauthenticated {
                code: AGENT_TOKEN_INVALID
            }
        );
        assert_eq!(GRANT_LIMIT, "grant_limit");
    }
}
