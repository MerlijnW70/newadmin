#![cfg(test)]

use config::ai::{
    DAILY_TOKEN_BUDGET_VAR, DEFAULT_DAILY_TOKEN_BUDGET, DEFAULT_EXTRACT_LARGE,
    DEFAULT_EXTRACT_SMALL, EXTRACT_LARGE_VAR, EXTRACT_SMALL_VAR,
};
use config::{AiSettings, ConfigError, Environment};

fn parse(pairs: &[(&str, &str)]) -> Result<AiSettings, ConfigError> {
    let owned: Vec<(String, String)> = pairs
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    let lookup = move |name: &str| {
        owned
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    AiSettings::from_lookup(&lookup, Environment::Development)
}

fn rejected(pairs: &[(&str, &str)]) -> (&'static str, String, String) {
    match parse(pairs) {
        Err(ConfigError::InvalidVar { var, value, reason }) => (var, value, reason),
        other => unreachable!("expected an invalid variable, got {other:?}"),
    }
}

#[test]
fn r1_the_extract_variables_have_their_names_and_defaults() {
    assert_eq!(
        [EXTRACT_SMALL_VAR, EXTRACT_LARGE_VAR],
        ["APP_AI_EXTRACT_MODEL_SMALL", "APP_AI_EXTRACT_MODEL_LARGE"]
    );
    assert_eq!(
        [DEFAULT_EXTRACT_SMALL, DEFAULT_EXTRACT_LARGE],
        ["claude-haiku-5-5", "claude-opus-5-5"]
    );
    let settings = parse(&[]).unwrap();
    assert_eq!(settings.extract_model_small, "claude-haiku-5-5");
    assert_eq!(settings.extract_model_large, "claude-opus-5-5");
    assert_eq!(settings, AiSettings::default());
}

#[test]
fn r1_the_extract_models_are_read_independently() {
    let pairs = [
        (EXTRACT_SMALL_VAR, "claude-small-test"),
        (EXTRACT_LARGE_VAR, "claude-large-test"),
    ];
    let settings = parse(&pairs).unwrap();
    assert_eq!(settings.extract_model_small, "claude-small-test");
    assert_eq!(settings.extract_model_large, "claude-large-test");
    assert_eq!(settings.model, "claude-opus-5-5");
    let small_only = parse(&[(EXTRACT_SMALL_VAR, "s")]).unwrap();
    assert_eq!(small_only.extract_model_small, "s");
    assert_eq!(small_only.extract_model_large, "claude-opus-5-5");
    let large_only = parse(&[(EXTRACT_LARGE_VAR, "l")]).unwrap();
    assert_eq!(large_only.extract_model_small, "claude-haiku-5-5");
    assert_eq!(large_only.extract_model_large, "l");
}

#[test]
fn r1_the_extract_models_are_one_to_a_hundred_allowed_characters() {
    let longest = "m".repeat(100);
    for var in [EXTRACT_SMALL_VAR, EXTRACT_LARGE_VAR] {
        for value in ["a", "claude-haiku-5.5", longest.as_str()] {
            let settings = parse(&[(var, value)]).unwrap();
            let read = match var {
                EXTRACT_SMALL_VAR => settings.extract_model_small,
                _ => settings.extract_model_large,
            };
            assert_eq!(read, value);
        }
        let too_long = "m".repeat(101);
        for value in ["", "Claude", "claude haiku", too_long.as_str()] {
            let (name, got, reason) = rejected(&[(var, value)]);
            assert_eq!((name, got.as_str()), (var, value));
            assert_eq!(reason, "must be 1 to 100 characters from a-z, 0-9, . and -");
        }
    }
}

#[test]
fn r5_the_daily_token_budget_defaults_to_two_million_and_is_positive() {
    assert_eq!(DAILY_TOKEN_BUDGET_VAR, "APP_AI_DAILY_TOKEN_BUDGET");
    assert_eq!(DEFAULT_DAILY_TOKEN_BUDGET, 2_000_000);
    assert_eq!(parse(&[]).unwrap().daily_token_budget, Some(2_000_000));
    assert_eq!(AiSettings::default().daily_token_budget, Some(2_000_000));
    for (value, expected) in [("1", 1), ("1000", 1000), ("18446744073709551615", u64::MAX)] {
        let settings = parse(&[(DAILY_TOKEN_BUDGET_VAR, value)]).unwrap();
        assert_eq!(settings.daily_token_budget, Some(expected));
    }
    for value in ["0", "-1", "x", "", "18446744073709551616"] {
        let (name, got, reason) = rejected(&[(DAILY_TOKEN_BUDGET_VAR, value)]);
        assert_eq!((name, got.as_str()), (DAILY_TOKEN_BUDGET_VAR, value));
        assert_eq!(
            reason,
            format!("must be a whole number from 1 to {}", u64::MAX)
        );
    }
}
