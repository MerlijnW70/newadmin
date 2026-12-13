use std::fmt;
use std::time::Duration;

use crate::ConfigError;
use crate::settings::{Environment, ranged, service_url};

pub const API_KEY_VAR: &str = "APP_ANTHROPIC_API_KEY";
pub const BASE_URL_VAR: &str = "APP_ANTHROPIC_BASE_URL";
pub const MODEL_VAR: &str = "APP_AI_MODEL";
pub const EXTRACT_SMALL_VAR: &str = "APP_AI_EXTRACT_MODEL_SMALL";
pub const EXTRACT_LARGE_VAR: &str = "APP_AI_EXTRACT_MODEL_LARGE";
pub const DAILY_TOKEN_BUDGET_VAR: &str = "APP_AI_DAILY_TOKEN_BUDGET";
pub const DEFAULT_DAILY_TOKEN_BUDGET: u64 = 2_000_000;
pub const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
pub const DEFAULT_MODEL: &str = "claude-opus-5-5";
pub const DEFAULT_EXTRACT_SMALL: &str = "claude-haiku-5-5";
pub const DEFAULT_EXTRACT_LARGE: &str = "claude-opus-5-5";
pub const DEFAULT_MAX_TOKENS: u32 = 16000;
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(120);
pub const MAX_MODEL_CHARS: usize = 100;

#[derive(Clone, PartialEq, Eq)]
pub struct SecretKey(String);

impl SecretKey {
    pub fn new(value: &str) -> Self {
        SecretKey(value.to_string())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

impl fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiSettings {
    pub api_key: Option<SecretKey>,
    pub base_url: String,
    pub model: String,
    pub extract_model_small: String,
    pub extract_model_large: String,
    pub max_tokens: u32,
    pub timeout: Duration,
    pub daily_token_budget: Option<u64>,
}

impl Default for AiSettings {
    fn default() -> Self {
        AiSettings {
            api_key: None,
            base_url: DEFAULT_BASE_URL.to_string(),
            model: DEFAULT_MODEL.to_string(),
            extract_model_small: DEFAULT_EXTRACT_SMALL.to_string(),
            extract_model_large: DEFAULT_EXTRACT_LARGE.to_string(),
            max_tokens: DEFAULT_MAX_TOKENS,
            timeout: DEFAULT_TIMEOUT,
            daily_token_budget: Some(DEFAULT_DAILY_TOKEN_BUDGET),
        }
    }
}

fn valid_model(model: &str) -> bool {
    (1..=MAX_MODEL_CHARS).contains(&model.len())
        && model
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
}

fn model_var(
    lookup: &dyn Fn(&str) -> Option<String>,
    var: &'static str,
    default: &str,
) -> Result<String, ConfigError> {
    let model = lookup(var).unwrap_or_else(|| default.to_string());
    if !valid_model(&model) {
        return Err(ConfigError::InvalidVar {
            var,
            value: model,
            reason: "must be 1 to 100 characters from a-z, 0-9, . and -".into(),
        });
    }
    Ok(model)
}

impl AiSettings {
    pub fn from_lookup(
        lookup: &dyn Fn(&str) -> Option<String>,
        env: Environment,
    ) -> Result<AiSettings, ConfigError> {
        let api_key = lookup(API_KEY_VAR)
            .filter(|value| !value.is_empty())
            .map(|value| SecretKey::new(&value));
        let base_url = service_url(lookup, env, BASE_URL_VAR, DEFAULT_BASE_URL)?;
        let model = model_var(lookup, MODEL_VAR, DEFAULT_MODEL)?;
        let extract_model_small = model_var(lookup, EXTRACT_SMALL_VAR, DEFAULT_EXTRACT_SMALL)?;
        let extract_model_large = model_var(lookup, EXTRACT_LARGE_VAR, DEFAULT_EXTRACT_LARGE)?;
        let max_tokens = ranged(lookup, "APP_AI_MAX_TOKENS", 16000, 1024, 64000)?;
        let timeout = ranged(lookup, "APP_AI_TIMEOUT_SECS", 120, 10, 600)?;
        let default_budget = DEFAULT_DAILY_TOKEN_BUDGET;
        let budget = ranged(lookup, DAILY_TOKEN_BUDGET_VAR, default_budget, 1, u64::MAX)?;
        Ok(AiSettings {
            api_key,
            base_url,
            model,
            extract_model_small,
            extract_model_large,
            max_tokens: max_tokens as u32,
            timeout: Duration::from_secs(timeout),
            daily_token_budget: Some(budget),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(env: Environment, pairs: &[(&str, &str)]) -> Result<AiSettings, ConfigError> {
        let owned: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        AiSettings::from_lookup(
            &move |name: &str| {
                owned
                    .iter()
                    .find(|(k, _)| k == name)
                    .map(|(_, v)| v.clone())
            },
            env,
        )
    }

    fn dev(pairs: &[(&str, &str)]) -> Result<AiSettings, ConfigError> {
        with(Environment::Development, pairs)
    }

    fn rejected(env: Environment, pairs: &[(&str, &str)]) -> (&'static str, String) {
        let error = with(env, pairs).unwrap_err();
        let ConfigError::InvalidVar { var, value, .. } = &error else {
            unreachable!("unexpected error {error:?}");
        };
        (var, value.clone())
    }

    #[test]
    fn r1_defaults() {
        let settings = dev(&[]).unwrap();
        assert_eq!(settings, AiSettings::default());
        assert_eq!(settings.api_key, None);
        assert_eq!(settings.base_url, "https://api.anthropic.com");
        assert_eq!(settings.model, "claude-opus-5-5");
        assert_eq!(settings.max_tokens, 16000);
        assert_eq!(settings.timeout, Duration::from_secs(120));
    }

    #[test]
    fn r1_key_is_read_and_empty_counts_as_none() {
        let settings = dev(&[("APP_ANTHROPIC_API_KEY", "test-key-not-real")]).unwrap();
        let key = settings.api_key.unwrap();
        assert_eq!(key.expose(), "test-key-not-real");
        assert_eq!(dev(&[("APP_ANTHROPIC_API_KEY", "")]).unwrap().api_key, None);
    }

    #[test]
    fn r1_secret_key_is_redacted() {
        let key = SecretKey::new("test-key-not-real");
        assert_eq!(format!("{key:?}"), "***");
        assert_eq!(key.to_string(), "***");
        let settings = dev(&[("APP_ANTHROPIC_API_KEY", "test-key-not-real")]).unwrap();
        let debug = format!("{settings:?}");
        assert!(!debug.contains("test-key-not-real"), "{debug}");
        assert!(debug.contains("api_key: Some(***)"), "{debug}");
    }

    #[test]
    fn r1_max_tokens_range_is_inclusive() {
        for (value, expected) in [("1024", 1024), ("64000", 64000), ("2048", 2048)] {
            let settings = dev(&[("APP_AI_MAX_TOKENS", value)]).unwrap();
            assert_eq!(settings.max_tokens, expected);
        }
        for value in ["1023", "64001", "x"] {
            let (var, got) = rejected(Environment::Development, &[("APP_AI_MAX_TOKENS", value)]);
            assert_eq!((var, got.as_str()), ("APP_AI_MAX_TOKENS", value));
        }
    }

    #[test]
    fn r1_timeout_range_is_inclusive() {
        for (value, secs) in [("10", 10), ("600", 600)] {
            let settings = dev(&[("APP_AI_TIMEOUT_SECS", value)]).unwrap();
            assert_eq!(settings.timeout, Duration::from_secs(secs));
        }
        for value in ["9", "601", "x"] {
            let (var, _) = rejected(Environment::Development, &[("APP_AI_TIMEOUT_SECS", value)]);
            assert_eq!(var, "APP_AI_TIMEOUT_SECS");
        }
    }

    #[test]
    fn r1_model_is_one_to_a_hundred_allowed_characters() {
        let long = "a".repeat(100);
        for value in ["claude-sonnet-4.5", "a", "z9", long.as_str()] {
            assert_eq!(dev(&[("APP_AI_MODEL", value)]).unwrap().model, value);
        }
        let too_long = "a".repeat(101);
        for value in [
            "",
            "Claude",
            "claude_x",
            "claude x",
            "claude/x",
            too_long.as_str(),
        ] {
            let (var, got) = rejected(Environment::Development, &[("APP_AI_MODEL", value)]);
            assert_eq!((var, got.as_str()), ("APP_AI_MODEL", value));
        }
    }

    #[test]
    fn r1_base_url_follows_the_rompslomp_rule() {
        let url = |env, value: &str| {
            with(env, &[("APP_ANTHROPIC_BASE_URL", value)]).map(|settings| settings.base_url)
        };
        for env in [
            Environment::Development,
            Environment::Test,
            Environment::Production,
        ] {
            assert_eq!(
                url(env, "https://ai.example.test").unwrap(),
                "https://ai.example.test"
            );
            for value in [
                "http://evil.example",
                "https://",
                "http://localhost.evil.example",
            ] {
                assert_eq!(
                    rejected(env, &[("APP_ANTHROPIC_BASE_URL", value)]).0,
                    BASE_URL_VAR
                );
            }
        }
        for value in ["http://127.0.0.1:4000", "http://localhost"] {
            assert_eq!(url(Environment::Development, value).unwrap(), value);
            assert_eq!(url(Environment::Test, value).unwrap(), value);
            let (var, _) = rejected(
                Environment::Production,
                &[("APP_ANTHROPIC_BASE_URL", value)],
            );
            assert_eq!(var, "APP_ANTHROPIC_BASE_URL");
        }
    }
}
