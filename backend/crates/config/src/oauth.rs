use crate::ConfigError;
use crate::settings::{Settings, ranged};

pub const ACCESS_TTL_VAR: &str = "APP_OAUTH_ACCESS_TTL_SECS";
pub const REFRESH_TTL_VAR: &str = "APP_OAUTH_REFRESH_TTL_DAYS";
pub const GRANT_TTL_VAR: &str = "APP_OAUTH_GRANT_TTL_DAYS";
pub const RESOURCE_PATH: &str = "/mcp";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OauthSettings {
    pub access_ttl_secs: u32,
    pub refresh_ttl_days: u32,
    pub grant_ttl_days: u32,
}

impl Default for OauthSettings {
    fn default() -> OauthSettings {
        OauthSettings {
            access_ttl_secs: 3600,
            refresh_ttl_days: 30,
            grant_ttl_days: 90,
        }
    }
}

impl OauthSettings {
    pub fn from_lookup(
        lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Result<OauthSettings, ConfigError> {
        let access = ranged(lookup, ACCESS_TTL_VAR, 3600, 300, 86_400)?;
        let refresh = ranged(lookup, REFRESH_TTL_VAR, 30, 1, 90)?;
        let grant = ranged(lookup, GRANT_TTL_VAR, 90, 1, 365)?;
        Ok(OauthSettings {
            access_ttl_secs: access as u32,
            refresh_ttl_days: refresh as u32,
            grant_ttl_days: grant as u32,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OauthIssuer {
    pub issuer: String,
    pub resource: String,
}

impl OauthIssuer {
    pub fn new(origin: &str) -> OauthIssuer {
        OauthIssuer {
            issuer: origin.to_string(),
            resource: format!("{origin}{RESOURCE_PATH}"),
        }
    }
}

impl Settings {
    pub fn oauth_issuer(&self) -> Option<OauthIssuer> {
        self.webauthn
            .as_ref()
            .map(|webauthn| OauthIssuer::new(&webauthn.origin))
    }
}
