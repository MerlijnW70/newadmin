use std::fmt;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use crate::ConfigError;
use crate::breach::breached_passwords;
use crate::mcp::McpSettings;
use crate::network::TrustedProxies;
use crate::oauth::OauthSettings;
use crate::outbox::OutboxSettings;
use crate::peppol::PeppolSettings;
use crate::secrets::DataKey;
use crate::web::WebSettings;
use crate::webauthn::WebauthnSettings;

pub const DATABASE_URL_VAR: &str = "APP_DATABASE_URL";
pub const ROMPSLOMP_URL_VAR: &str = "APP_ROMPSLOMP_BASE_URL";
pub const DEFAULT_ROMPSLOMP_URL: &str = "https://api.rompslomp.nl";
const LOCAL_URLS: [&str; 2] = ["http://127.0.0.1", "http://localhost"];
const DATABASE_SCHEMES: [&str; 2] = ["postgres://", "postgresql://"];

#[derive(Clone, PartialEq, Eq)]
pub struct SecretUrl(String);

impl SecretUrl {
    fn parse(value: String) -> Result<Self, ConfigError> {
        if DATABASE_SCHEMES
            .iter()
            .any(|scheme| value.starts_with(scheme))
        {
            return Ok(SecretUrl(value));
        }
        Err(ConfigError::InvalidVar {
            var: DATABASE_URL_VAR,
            value: redact(&value),
            reason: "must start with postgres:// or postgresql://".into(),
        })
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SecretUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&redact(&self.0))
    }
}

impl fmt::Debug for SecretUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&redact(&self.0))
    }
}

fn redact(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let location = rest.rsplit_once('@').map_or(rest, |(_, location)| location);
    let location = location.split(['?', '#']).next().unwrap_or_default();
    format!("{scheme}://***@{location}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Environment {
    Development,
    Test,
    Production,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub bind: SocketAddr,
    pub env: Environment,
    pub body_limit_bytes: usize,
    pub request_timeout: Duration,
    pub log: String,
    pub database_url: Option<SecretUrl>,
    pub db_max_connections: u32,
    pub allow_signup: bool,
    pub rompslomp_base_url: String,
    pub import_timeout: Duration,
    pub trusted_proxies: TrustedProxies,
    pub data_key: Option<DataKey>,
    pub webauthn: Option<WebauthnSettings>,
    pub breached_passwords: Option<PathBuf>,
    pub outbox: OutboxSettings,
    pub mcp: McpSettings,
    pub oauth: OauthSettings,
    pub peppol: PeppolSettings,
    pub web: WebSettings,
}

impl Settings {
    pub fn from_lookup(lookup: &dyn Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let bind = match lookup("APP_BIND") {
            Some(value) => value.parse().map_err(|_| ConfigError::InvalidVar {
                var: "APP_BIND",
                value,
                reason: "must be a socket address such as 127.0.0.1:8080".into(),
            })?,
            None => SocketAddr::from(([127, 0, 0, 1], 8080)),
        };
        let env = match lookup("APP_ENV").as_deref() {
            None | Some("development") => Environment::Development,
            Some("test") => Environment::Test,
            Some("production") => Environment::Production,
            Some(other) => {
                return Err(ConfigError::InvalidVar {
                    var: "APP_ENV",
                    value: other.to_string(),
                    reason: "must be development, test or production".into(),
                });
            }
        };
        let body_limit_bytes = ranged(lookup, "APP_BODY_LIMIT_BYTES", 1_048_576, 1024, 10_485_760)?;
        let timeout_secs = ranged(lookup, "APP_REQUEST_TIMEOUT_SECS", 30, 1, 300)?;
        let import_secs = ranged(lookup, "APP_IMPORT_TIMEOUT_SECS", 600, 30, 3600)?;
        let rompslomp_base_url =
            service_url(lookup, env, ROMPSLOMP_URL_VAR, DEFAULT_ROMPSLOMP_URL)?;
        let database_url = lookup(DATABASE_URL_VAR).map(SecretUrl::parse).transpose()?;
        let db_max_connections = ranged(lookup, "APP_DB_MAX_CONNECTIONS", 10, 1, 100)?;
        let allow_signup = match lookup("APP_ALLOW_SIGNUP").as_deref() {
            None => env != Environment::Production,
            Some("true") => true,
            Some("false") => false,
            Some(other) => {
                return Err(ConfigError::InvalidVar {
                    var: "APP_ALLOW_SIGNUP",
                    value: other.to_string(),
                    reason: "must be true or false".into(),
                });
            }
        };
        Ok(Settings {
            bind,
            env,
            body_limit_bytes,
            request_timeout: Duration::from_secs(timeout_secs),
            log: lookup("APP_LOG").unwrap_or_else(|| "info".to_string()),
            database_url,
            db_max_connections,
            allow_signup,
            rompslomp_base_url,
            import_timeout: Duration::from_secs(import_secs),
            trusted_proxies: TrustedProxies::from_lookup(lookup)?,
            data_key: DataKey::from_lookup(lookup)?,
            webauthn: None,
            breached_passwords: breached_passwords(lookup),
            outbox: OutboxSettings::from_lookup(lookup)?,
            mcp: McpSettings::from_lookup(lookup)?,
            oauth: OauthSettings::from_lookup(lookup)?,
            peppol: PeppolSettings::from_lookup(lookup)?,
            web: WebSettings::from_lookup(lookup),
        })
    }

    pub fn is_production(&self) -> bool {
        self.env == Environment::Production
    }
}

fn is_local(value: &str) -> bool {
    LOCAL_URLS.iter().any(|prefix| {
        value
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/']))
    })
}

pub(crate) fn service_url(
    lookup: &dyn Fn(&str) -> Option<String>,
    env: Environment,
    var: &'static str,
    default: &str,
) -> Result<String, ConfigError> {
    let value = lookup(var).unwrap_or_else(|| default.to_string());
    let secure = value.len() > "https://".len() && value.starts_with("https://");
    if secure || (env != Environment::Production && is_local(&value)) {
        return Ok(value);
    }
    Err(ConfigError::InvalidVar {
        var,
        value,
        reason:
            "must start with https:// (http://127.0.0.1 or http://localhost outside production)"
                .into(),
    })
}

pub(crate) fn ranged<T>(
    lookup: &dyn Fn(&str) -> Option<String>,
    var: &'static str,
    default: T,
    min: T,
    max: T,
) -> Result<T, ConfigError>
where
    T: std::str::FromStr + PartialOrd + fmt::Display + Copy,
{
    let Some(value) = lookup(var) else {
        return Ok(default);
    };
    match value.parse::<T>() {
        Ok(number) if (min..=max).contains(&number) => Ok(number),
        _ => Err(ConfigError::InvalidVar {
            var,
            value,
            reason: format!("must be a whole number from {min} to {max}"),
        }),
    }
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
