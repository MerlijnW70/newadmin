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
            body_limit_bytes: body_limit_bytes as usize,
            request_timeout: Duration::from_secs(timeout_secs),
            log: lookup("APP_LOG").unwrap_or_else(|| "info".to_string()),
            database_url,
            db_max_connections: db_max_connections as u32,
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

pub(crate) fn ranged(
    lookup: &dyn Fn(&str) -> Option<String>,
    var: &'static str,
    default: u64,
    min: u64,
    max: u64,
) -> Result<u64, ConfigError> {
    let Some(value) = lookup(var) else {
        return Ok(default);
    };
    match value.parse::<u64>() {
        Ok(number) if (min..=max).contains(&number) => Ok(number),
        _ => Err(ConfigError::InvalidVar {
            var,
            value,
            reason: format!("must be a whole number from {min} to {max}"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(pairs: &[(&str, &str)]) -> Result<Settings, ConfigError> {
        let owned: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Settings::from_lookup(&move |name: &str| {
            owned
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
        })
    }

    fn rejected_var(pairs: &[(&str, &str)]) -> &'static str {
        let error = with(pairs).unwrap_err();
        let ConfigError::InvalidVar { var, .. } = &error else {
            unreachable!("unexpected error {error:?}");
        };
        assert!(error.to_string().contains(var));
        var
    }

    #[test]
    fn defaults_apply_when_nothing_is_set() {
        let settings = with(&[]).unwrap();
        assert_eq!(
            settings,
            Settings {
                bind: "127.0.0.1:8080".parse().unwrap(),
                env: Environment::Development,
                body_limit_bytes: 1_048_576,
                request_timeout: Duration::from_secs(30),
                log: "info".into(),
                database_url: None,
                db_max_connections: 10,
                allow_signup: true,
                rompslomp_base_url: "https://api.rompslomp.nl".into(),
                import_timeout: Duration::from_secs(600),
                trusted_proxies: TrustedProxies::default(),
                data_key: None,
                webauthn: None,
                breached_passwords: None,
                outbox: OutboxSettings::default(),
                mcp: McpSettings::default(),
                oauth: OauthSettings::default(),
                peppol: PeppolSettings::default(),
            }
        );
        assert!(!settings.is_production());
    }

    #[test]
    fn explicit_values_are_used() {
        let settings = with(&[
            ("APP_BIND", "0.0.0.0:9000"),
            ("APP_ENV", "production"),
            ("APP_BODY_LIMIT_BYTES", "2048"),
            ("APP_REQUEST_TIMEOUT_SECS", "5"),
            ("APP_LOG", "debug"),
        ])
        .unwrap();
        assert_eq!(settings.bind, "0.0.0.0:9000".parse().unwrap());
        assert_eq!(settings.env, Environment::Production);
        assert!(settings.is_production());
        assert_eq!(settings.body_limit_bytes, 2048);
        assert_eq!(settings.request_timeout, Duration::from_secs(5));
        assert_eq!(settings.log, "debug");
    }

    #[test]
    fn every_environment_name_is_accepted() {
        assert_eq!(
            with(&[("APP_ENV", "development")]).unwrap().env,
            Environment::Development
        );
        let test = with(&[("APP_ENV", "test")]).unwrap();
        assert_eq!(test.env, Environment::Test);
        assert!(!test.is_production());
    }

    #[test]
    fn allow_signup_defaults_by_environment() {
        for (env, expected) in [("development", true), ("test", true), ("production", false)] {
            let settings = with(&[("APP_ENV", env)]).unwrap();
            assert_eq!(settings.allow_signup, expected, "{env}");
        }
    }

    #[test]
    fn allow_signup_accepts_true_and_false() {
        for env in ["development", "production"] {
            for (value, expected) in [("true", true), ("false", false)] {
                let settings = with(&[("APP_ENV", env), ("APP_ALLOW_SIGNUP", value)]).unwrap();
                assert_eq!(settings.allow_signup, expected, "{env} {value}");
            }
        }
    }

    #[test]
    fn invalid_allow_signup_names_the_variable() {
        for value in ["yes", "True", "1", ""] {
            assert_eq!(
                rejected_var(&[("APP_ALLOW_SIGNUP", value)]),
                "APP_ALLOW_SIGNUP",
                "{value}"
            );
        }
    }

    #[test]
    fn range_bounds_are_inclusive() {
        for (var, value) in [
            ("APP_BODY_LIMIT_BYTES", "1024"),
            ("APP_BODY_LIMIT_BYTES", "10485760"),
            ("APP_REQUEST_TIMEOUT_SECS", "1"),
            ("APP_REQUEST_TIMEOUT_SECS", "300"),
        ] {
            assert!(with(&[(var, value)]).is_ok(), "{var}={value}");
        }
        assert_eq!(
            with(&[("APP_BODY_LIMIT_BYTES", "10485760")])
                .unwrap()
                .body_limit_bytes,
            10_485_760
        );
    }

    #[test]
    fn body_limit_below_minimum_names_the_variable() {
        assert_eq!(
            rejected_var(&[("APP_BODY_LIMIT_BYTES", "10")]),
            "APP_BODY_LIMIT_BYTES"
        );
    }

    #[test]
    fn unknown_environment_names_the_variable() {
        assert_eq!(rejected_var(&[("APP_ENV", "staging")]), "APP_ENV");
    }

    #[test]
    fn every_invalid_variable_names_itself() {
        for (var, value) in [
            ("APP_BIND", "localhost"),
            ("APP_BIND", ""),
            ("APP_ENV", "Production"),
            ("APP_ENV", ""),
            ("APP_BODY_LIMIT_BYTES", "1023"),
            ("APP_BODY_LIMIT_BYTES", "10485761"),
            ("APP_BODY_LIMIT_BYTES", "-5"),
            ("APP_BODY_LIMIT_BYTES", "1mb"),
            ("APP_REQUEST_TIMEOUT_SECS", "0"),
            ("APP_REQUEST_TIMEOUT_SECS", "301"),
            ("APP_REQUEST_TIMEOUT_SECS", "abc"),
            ("APP_DB_MAX_CONNECTIONS", "0"),
            ("APP_DB_MAX_CONNECTIONS", "101"),
            ("APP_DB_MAX_CONNECTIONS", "ten"),
            ("APP_DATABASE_URL", "mysql://x"),
            ("APP_DATABASE_URL", ""),
        ] {
            assert_eq!(rejected_var(&[(var, value)]), var, "{var}={value}");
        }
    }

    #[test]
    fn e7_non_postgres_database_url_names_the_variable() {
        let error = with(&[("APP_DATABASE_URL", "mysql://x")]).unwrap_err();
        assert!(error.to_string().contains("APP_DATABASE_URL"), "{error}");
        assert_eq!(
            rejected_var(&[("APP_DATABASE_URL", "mysql://x")]),
            "APP_DATABASE_URL"
        );
    }

    #[test]
    fn e7_rejected_database_url_does_not_show_its_password() {
        let error = with(&[("APP_DATABASE_URL", "mysql://app:s3cret@h:1/db")]).unwrap_err();
        let text = error.to_string();
        assert!(!text.contains("s3cret"), "{text}");
        assert!(text.contains("mysql://***@h:1/db"), "{text}");
    }

    #[test]
    fn e7_zero_max_connections_is_rejected() {
        assert_eq!(
            rejected_var(&[("APP_DB_MAX_CONNECTIONS", "0")]),
            "APP_DB_MAX_CONNECTIONS"
        );
    }

    #[test]
    fn max_connections_bounds_are_inclusive() {
        for (value, expected) in [("1", 1), ("100", 100), ("42", 42)] {
            let settings = with(&[("APP_DB_MAX_CONNECTIONS", value)]).unwrap();
            assert_eq!(settings.db_max_connections, expected);
        }
    }

    #[test]
    fn e8_debug_output_hides_the_database_password() {
        let url = "postgres://app:s3cret@h:1/db";
        let settings = with(&[("APP_DATABASE_URL", url)]).unwrap();
        let debug = format!("{settings:?}");
        assert!(!debug.contains("s3cret"), "{debug}");
        assert!(debug.contains("postgres://***@h:1/db"), "{debug}");
        let secret = settings.database_url.unwrap();
        assert_eq!(secret.expose(), url);
        assert_eq!(secret.to_string(), "postgres://***@h:1/db");
        assert_eq!(format!("{secret:?}"), "postgres://***@h:1/db");
    }

    #[test]
    fn both_postgres_schemes_are_accepted() {
        for url in ["postgres://a:b@h:1/db", "postgresql://a:b@h:1/db"] {
            let settings = with(&[("APP_DATABASE_URL", url)]).unwrap();
            assert_eq!(settings.database_url.unwrap().expose(), url);
        }
    }

    #[test]
    fn redaction_keeps_only_scheme_host_port_and_database() {
        let cases = [
            ("postgres://app:s3cret@h:1/db", "postgres://***@h:1/db"),
            ("postgresql://app@h:1/db", "postgresql://***@h:1/db"),
            ("postgres://h:1/db", "postgres://***@h:1/db"),
            ("postgres://a:p@ss@h:1/db", "postgres://***@h:1/db"),
            (
                "postgres://a:b@h:1/db?password=s3cret",
                "postgres://***@h:1/db",
            ),
            ("postgres://a:b@h:1/db#s3cret", "postgres://***@h:1/db"),
            ("no-scheme", "://***@no-scheme"),
        ];
        for (url, expected) in cases {
            assert_eq!(redact(url), expected, "{url}");
        }
    }

    #[test]
    fn e8_rompslomp_url_is_https_or_local_outside_production() {
        let url = |env: &str, value: &str| {
            with(&[("APP_ENV", env), ("APP_ROMPSLOMP_BASE_URL", value)])
                .map(|settings| settings.rompslomp_base_url)
        };
        for env in ["development", "test", "production"] {
            let secure = url(env, "https://api.example.test").unwrap();
            assert_eq!(secure, "https://api.example.test");
            for value in ["http://evil.example", "https://", "ftp://127.0.0.1", ""] {
                let error = url(env, value).unwrap_err();
                assert!(error.to_string().contains("APP_ROMPSLOMP_BASE_URL"));
            }
            for value in [
                "http://localhost.evil.example",
                "http://127.0.0.1.evil.example",
            ] {
                assert!(url(env, value).is_err(), "{env} {value}");
            }
        }
        for value in [
            "http://127.0.0.1:1234",
            "http://127.0.0.1",
            "http://localhost/x",
        ] {
            assert_eq!(url("development", value).unwrap(), value);
            assert_eq!(url("test", value).unwrap(), value);
            assert_eq!(
                rejected_var(&[("APP_ENV", "production"), ("APP_ROMPSLOMP_BASE_URL", value)]),
                "APP_ROMPSLOMP_BASE_URL"
            );
        }
    }

    #[test]
    fn import_timeout_is_thirty_to_thirty_six_hundred_seconds() {
        for (value, secs) in [("30", 30), ("3600", 3600)] {
            let settings = with(&[("APP_IMPORT_TIMEOUT_SECS", value)]).unwrap();
            assert_eq!(settings.import_timeout, Duration::from_secs(secs));
        }
        for value in ["29", "3601", "x"] {
            assert_eq!(
                rejected_var(&[("APP_IMPORT_TIMEOUT_SECS", value)]),
                "APP_IMPORT_TIMEOUT_SECS"
            );
        }
    }
}
