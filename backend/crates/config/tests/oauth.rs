#![cfg(test)]

use config::oauth::{ACCESS_TTL_VAR, GRANT_TTL_VAR, REFRESH_TTL_VAR, RESOURCE_PATH};
use config::{ConfigError, OauthIssuer, OauthSettings, Settings, WebauthnSettings};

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

fn parse(pairs: &[(&str, &str)]) -> Result<OauthSettings, ConfigError> {
    OauthSettings::from_lookup(&lookup(pairs))
}

#[test]
fn r1_the_variables_have_their_names() {
    assert_eq!(
        [ACCESS_TTL_VAR, REFRESH_TTL_VAR, GRANT_TTL_VAR],
        [
            "APP_OAUTH_ACCESS_TTL_SECS",
            "APP_OAUTH_REFRESH_TTL_DAYS",
            "APP_OAUTH_GRANT_TTL_DAYS"
        ]
    );
    assert_eq!(RESOURCE_PATH, "/mcp");
}

#[test]
fn r1_defaults_apply_when_nothing_is_set() {
    let expected = OauthSettings {
        access_ttl_secs: 3600,
        refresh_ttl_days: 30,
        grant_ttl_days: 90,
    };
    assert_eq!(parse(&[]).unwrap(), expected);
    assert_eq!(OauthSettings::default(), expected);
    let settings = Settings::from_lookup(&lookup(&[])).unwrap();
    assert_eq!(settings.oauth, expected);
}

#[test]
fn r1_lifetimes_are_read_with_inclusive_bounds() {
    for (value, secs) in [
        ("300", 300),
        ("301", 301),
        ("86399", 86_399),
        ("86400", 86_400),
    ] {
        let settings = parse(&[(ACCESS_TTL_VAR, value)]).unwrap();
        assert_eq!(settings.access_ttl_secs, secs, "{value}");
    }
    for (value, days) in [("1", 1), ("2", 2), ("89", 89), ("90", 90)] {
        let settings = parse(&[(REFRESH_TTL_VAR, value)]).unwrap();
        assert_eq!(settings.refresh_ttl_days, days, "{value}");
    }
    for (value, days) in [("1", 1), ("2", 2), ("364", 364), ("365", 365)] {
        let settings = parse(&[(GRANT_TTL_VAR, value)]).unwrap();
        assert_eq!(settings.grant_ttl_days, days, "{value}");
    }
    let all = [
        (ACCESS_TTL_VAR, "900"),
        (REFRESH_TTL_VAR, "7"),
        (GRANT_TTL_VAR, "180"),
    ];
    let settings = Settings::from_lookup(&lookup(&all)).unwrap();
    let expected = OauthSettings {
        access_ttl_secs: 900,
        refresh_ttl_days: 7,
        grant_ttl_days: 180,
    };
    assert_eq!(settings.oauth, expected);
}

#[test]
fn r1_out_of_range_lifetimes_are_startup_errors_naming_the_variable() {
    let cases = [
        (
            ACCESS_TTL_VAR,
            ["299", "86401", "-1", "", "1h"],
            "from 300 to 86400",
        ),
        (
            REFRESH_TTL_VAR,
            ["0", "91", "-1", "", "30d"],
            "from 1 to 90",
        ),
        (
            GRANT_TTL_VAR,
            ["0", "366", "-1", "", "1.5"],
            "from 1 to 365",
        ),
    ];
    for (name, values, range) in cases {
        for value in values {
            let error = parse(&[(name, value)]).unwrap_err();
            let ConfigError::InvalidVar {
                var,
                value: shown,
                reason,
            } = &error
            else {
                panic!("expected ConfigError::InvalidVar, got {error:?}");
            };
            assert_eq!((*var, shown.as_str()), (name, value));
            assert_eq!(reason, &format!("must be a whole number {range}"));
            let error = Settings::from_lookup(&lookup(&[(name, value)])).unwrap_err();
            assert!(error.to_string().contains(name), "{error}");
        }
    }
}

#[test]
fn r1_the_issuer_is_the_public_origin_and_the_resource_its_mcp_path() {
    let mut settings = Settings::from_lookup(&lookup(&[])).unwrap();
    assert_eq!(settings.oauth_issuer(), None);
    let webauthn = WebauthnSettings::parse("https://app.example.com", None, "Test App");
    settings.webauthn = Some(webauthn.unwrap());
    let expected = OauthIssuer {
        issuer: "https://app.example.com".into(),
        resource: "https://app.example.com/mcp".into(),
    };
    assert_eq!(settings.oauth_issuer(), Some(expected.clone()));
    assert_eq!(OauthIssuer::new("https://app.example.com"), expected);
    let local = OauthIssuer::new("http://localhost:5180");
    assert_eq!(local.resource, "http://localhost:5180/mcp");
}

#[test]
fn r1_the_repository_env_example_documents_the_lifetimes() {
    let text = include_str!("../../../../.env.example");
    assert!(text.contains("\nAPP_OAUTH_ACCESS_TTL_SECS=3600\n"));
    assert!(text.contains("\nAPP_OAUTH_REFRESH_TTL_DAYS=30\n"));
    assert!(text.contains("\nAPP_OAUTH_GRANT_TTL_DAYS=90\n"));
}
