#![cfg(test)]

use std::time::Duration;

use config::outbox::{BATCH_VAR, LEASE_SECS_VAR, MAX_ATTEMPTS_VAR, POLL_MS_VAR};
use config::{ConfigError, OutboxSettings, Settings};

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

fn parse(pairs: &[(&str, &str)]) -> Result<OutboxSettings, ConfigError> {
    OutboxSettings::from_lookup(&lookup(pairs))
}

#[test]
fn the_variables_have_their_names() {
    assert_eq!(
        [POLL_MS_VAR, MAX_ATTEMPTS_VAR, LEASE_SECS_VAR, BATCH_VAR],
        [
            "APP_OUTBOX_POLL_MS",
            "APP_OUTBOX_MAX_ATTEMPTS",
            "APP_OUTBOX_LEASE_SECS",
            "APP_OUTBOX_BATCH"
        ]
    );
}

#[test]
fn defaults_apply_when_nothing_is_set() {
    let expected = OutboxSettings {
        poll: Duration::from_millis(1000),
        max_attempts: 8,
        lease: Duration::from_secs(60),
        batch: 50,
    };
    assert_eq!(parse(&[]).unwrap(), expected);
    assert_eq!(OutboxSettings::default(), expected);
}

#[test]
fn explicit_values_are_used() {
    let settings = parse(&[
        (POLL_MS_VAR, "250"),
        (MAX_ATTEMPTS_VAR, "3"),
        (LEASE_SECS_VAR, "120"),
        (BATCH_VAR, "10"),
    ])
    .unwrap();
    let expected = OutboxSettings {
        poll: Duration::from_millis(250),
        max_attempts: 3,
        lease: Duration::from_secs(120),
        batch: 10,
    };
    assert_eq!(settings, expected);
}

#[test]
fn range_bounds_are_inclusive() {
    let low = parse(&[
        (POLL_MS_VAR, "100"),
        (MAX_ATTEMPTS_VAR, "1"),
        (LEASE_SECS_VAR, "5"),
        (BATCH_VAR, "1"),
    ])
    .unwrap();
    assert_eq!(
        low,
        OutboxSettings {
            poll: Duration::from_millis(100),
            max_attempts: 1,
            lease: Duration::from_secs(5),
            batch: 1,
        }
    );
    let high = parse(&[
        (POLL_MS_VAR, "60000"),
        (MAX_ATTEMPTS_VAR, "50"),
        (LEASE_SECS_VAR, "3600"),
        (BATCH_VAR, "500"),
    ])
    .unwrap();
    assert_eq!(
        high,
        OutboxSettings {
            poll: Duration::from_millis(60_000),
            max_attempts: 50,
            lease: Duration::from_secs(3600),
            batch: 500,
        }
    );
}

#[test]
fn invalid_values_are_startup_errors_naming_the_variable() {
    let cases = [
        (POLL_MS_VAR, "99", "100 to 60000"),
        (POLL_MS_VAR, "60001", "100 to 60000"),
        (POLL_MS_VAR, "fast", "100 to 60000"),
        (MAX_ATTEMPTS_VAR, "0", "1 to 50"),
        (MAX_ATTEMPTS_VAR, "51", "1 to 50"),
        (MAX_ATTEMPTS_VAR, "-1", "1 to 50"),
        (LEASE_SECS_VAR, "4", "5 to 3600"),
        (LEASE_SECS_VAR, "3601", "5 to 3600"),
        (LEASE_SECS_VAR, "", "5 to 3600"),
        (BATCH_VAR, "0", "1 to 500"),
        (BATCH_VAR, "501", "1 to 500"),
        (BATCH_VAR, "1.5", "1 to 500"),
    ];
    for (var, value, range) in cases {
        let error = parse(&[(var, value)]).unwrap_err();
        let ConfigError::InvalidVar {
            var: named,
            value: shown,
            reason,
        } = &error
        else {
            panic!("expected ConfigError::InvalidVar, got {error:?}");
        };
        assert_eq!((*named, shown.as_str()), (var, value));
        assert_eq!(reason, &format!("must be a whole number from {range}"));
        let error = Settings::from_lookup(&lookup(&[(var, value)])).unwrap_err();
        assert!(error.to_string().contains(var), "{error}");
    }
}

#[test]
fn settings_carry_the_outbox_settings() {
    let settings = Settings::from_lookup(&lookup(&[(LEASE_SECS_VAR, "30")])).unwrap();
    assert_eq!(
        settings.outbox,
        OutboxSettings {
            lease: Duration::from_secs(30),
            ..OutboxSettings::default()
        }
    );
    assert_eq!(
        Settings::from_lookup(&lookup(&[])).unwrap().outbox,
        OutboxSettings::default()
    );
}
