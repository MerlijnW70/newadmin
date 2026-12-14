#![cfg(test)]

use config::mcp::{ALLOWED_ORIGINS_VAR, CALLS_PER_MINUTE_VAR};
use config::{ConfigError, McpSettings, Settings};

fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let owned: Vec<(String, String)> = pairs
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    move |name: &str| {
        owned
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    }
}

fn parse(pairs: &[(&str, &str)]) -> Result<McpSettings, ConfigError> {
    McpSettings::from_lookup(&lookup(pairs))
}

fn origins(value: &str) -> Vec<String> {
    parse(&[(ALLOWED_ORIGINS_VAR, value)])
        .unwrap()
        .allowed_origins
}

#[test]
fn r5_r6_the_variables_have_their_names() {
    assert_eq!(
        [CALLS_PER_MINUTE_VAR, ALLOWED_ORIGINS_VAR],
        ["APP_MCP_CALLS_PER_MINUTE", "APP_MCP_ALLOWED_ORIGINS"]
    );
}

#[test]
fn r5_r6_defaults_apply_when_nothing_is_set() {
    let expected = McpSettings {
        calls_per_minute: 120,
        allowed_origins: Vec::new(),
    };
    assert_eq!(parse(&[]).unwrap(), expected);
    assert_eq!(McpSettings::default(), expected);
}

#[test]
fn r5_the_limit_is_read_with_inclusive_bounds() {
    for (value, limit) in [
        ("1", 1),
        ("2", 2),
        ("120", 120),
        ("9999", 9999),
        ("10000", 10_000),
    ] {
        let settings = parse(&[(CALLS_PER_MINUTE_VAR, value)]).unwrap();
        assert_eq!(settings.calls_per_minute, limit, "{value}");
    }
}

#[test]
fn r5_invalid_limits_are_startup_errors_naming_the_variable() {
    for value in ["0", "10001", "-1", "", "1.5", "many"] {
        let error = parse(&[(CALLS_PER_MINUTE_VAR, value)]).unwrap_err();
        let ConfigError::InvalidVar {
            var,
            value: shown,
            reason,
        } = &error
        else {
            panic!("expected ConfigError::InvalidVar, got {error:?}");
        };
        assert_eq!((*var, shown.as_str()), (CALLS_PER_MINUTE_VAR, value));
        assert_eq!(reason, "must be a whole number from 1 to 10000");
        let error = Settings::from_lookup(&lookup(&[(CALLS_PER_MINUTE_VAR, value)])).unwrap_err();
        assert!(error.to_string().contains(CALLS_PER_MINUTE_VAR), "{error}");
    }
}

#[test]
fn r6_allowed_origins_are_comma_separated_and_trimmed() {
    assert_eq!(
        origins("https://agent.example.com"),
        ["https://agent.example.com"]
    );
    assert_eq!(
        origins(" https://agent.example.com , http://localhost:5180,,"),
        ["https://agent.example.com", "http://localhost:5180"]
    );
    assert_eq!(origins(""), Vec::<String>::new());
    assert_eq!(origins(" , "), Vec::<String>::new());
}

#[test]
fn r5_r6_settings_carry_the_mcp_settings() {
    let pairs = [
        (CALLS_PER_MINUTE_VAR, "30"),
        (ALLOWED_ORIGINS_VAR, "https://agent.example.com"),
    ];
    let settings = Settings::from_lookup(&lookup(&pairs)).unwrap();
    let expected = McpSettings {
        calls_per_minute: 30,
        allowed_origins: vec!["https://agent.example.com".into()],
    };
    assert_eq!(settings.mcp, expected);
    let defaults = Settings::from_lookup(&lookup(&[])).unwrap();
    assert_eq!(defaults.mcp, McpSettings::default());
}

#[test]
fn r5_r6_the_repository_env_example_documents_both_variables() {
    let text = include_str!("../../../../.env.example");
    assert!(text.contains("\nAPP_MCP_CALLS_PER_MINUTE=120\n"));
    assert!(text.contains("\nAPP_MCP_ALLOWED_ORIGINS=\n"));
}
