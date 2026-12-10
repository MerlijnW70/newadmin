use std::net::SocketAddr;
use std::time::Duration;

use crate::ConfigError;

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
        Ok(Settings {
            bind,
            env,
            body_limit_bytes: body_limit_bytes as usize,
            request_timeout: Duration::from_secs(timeout_secs),
            log: lookup("APP_LOG").unwrap_or_else(|| "info".to_string()),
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
        ] {
            assert_eq!(rejected_var(&[(var, value)]), var, "{var}={value}");
        }
    }
}
