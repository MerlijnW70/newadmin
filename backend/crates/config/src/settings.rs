use std::fmt;
use std::net::SocketAddr;
use std::time::Duration;

use crate::ConfigError;

pub const DATABASE_URL_VAR: &str = "APP_DATABASE_URL";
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
        })
    }

    pub fn is_production(&self) -> bool {
        self.env == Environment::Production
    }
}

fn ranged(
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
}
