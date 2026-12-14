#![cfg(test)]

use config::webauthn::{PUBLIC_ORIGIN_VAR, RP_ID_VAR};
use config::{ConfigError, Settings, WebauthnSettings};

const NAME: &str = "Ledger Lane";

fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let owned: Vec<(String, String)> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    move |name: &str| {
        owned
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    }
}

fn load(pairs: &[(&str, &str)]) -> Result<Option<WebauthnSettings>, ConfigError> {
    WebauthnSettings::from_lookup(&lookup(pairs), NAME)
}

fn origin(value: &str) -> Result<Option<WebauthnSettings>, ConfigError> {
    load(&[(PUBLIC_ORIGIN_VAR, value)])
}

fn rejected(pairs: &[(&str, &str)]) -> (&'static str, String) {
    let error = load(pairs).unwrap_err();
    let text = error.to_string();
    let ConfigError::InvalidVar { var, value, .. } = error else {
        panic!("expected ConfigError::InvalidVar, got {error:?}");
    };
    assert!(text.contains(var), "{text}");
    (var, value)
}

fn settings(origin: &str, rp_id: &str) -> WebauthnSettings {
    WebauthnSettings {
        origin: origin.into(),
        rp_id: rp_id.into(),
        rp_name: NAME.into(),
    }
}

#[test]
fn r1_variable_names() {
    assert_eq!(PUBLIC_ORIGIN_VAR, "APP_PUBLIC_ORIGIN");
    assert_eq!(RP_ID_VAR, "APP_WEBAUTHN_RP_ID");
}

#[test]
fn r1_an_https_origin_becomes_settings_with_the_host_as_rp_id() {
    let parsed = origin("https://app.example.com").unwrap();
    assert_eq!(
        parsed,
        Some(settings("https://app.example.com", "app.example.com"))
    );
    let parsed = origin(" HTTPS://App.Example.com:8443 ").unwrap();
    assert_eq!(
        parsed,
        Some(settings("https://app.example.com:8443", "app.example.com"))
    );
}

#[test]
fn r1_http_is_allowed_for_localhost_and_loopback_only() {
    let parsed = origin("http://localhost:5180").unwrap();
    assert_eq!(parsed, Some(settings("http://localhost:5180", "localhost")));
    let parsed = origin("http://localhost:5173").unwrap();
    assert_eq!(parsed, Some(settings("http://localhost:5173", "localhost")));
    let parsed = origin("http://127.0.0.1:5180").unwrap();
    assert_eq!(parsed, Some(settings("http://127.0.0.1:5180", "127.0.0.1")));
    let parsed = origin("http://localhost").unwrap();
    assert_eq!(parsed, Some(settings("http://localhost", "localhost")));
    for value in ["http://app.example.com", "http://192.0.2.1:5180"] {
        assert_eq!(rejected(&[(PUBLIC_ORIGIN_VAR, value)]).0, PUBLIC_ORIGIN_VAR);
    }
}

#[test]
fn r1_origins_with_a_path_or_bad_parts_are_rejected() {
    for value in [
        "https://app.example.com/",
        "https://app.example.com/login",
        "https://app.example.com?x=1",
        "https://app.example.com#top",
        "https://user@app.example.com",
        "https://",
        "https://:443",
        "https://app.example.com:",
        "https://app.example.com:0",
        "https://app.example.com:65536",
        "https://app.example.com:+80",
        "https://app..example.com",
        "https://-app.example.com",
        "https://app-.example.com",
        "https://app_x.example.com",
        "ftp://app.example.com",
        "app.example.com",
        "//app.example.com",
    ] {
        let (var, shown) = rejected(&[(PUBLIC_ORIGIN_VAR, value)]);
        assert_eq!((var, shown.as_str()), (PUBLIC_ORIGIN_VAR, value));
    }
    let long = format!("https://{}.example.com", "a".repeat(64));
    assert_eq!(rejected(&[(PUBLIC_ORIGIN_VAR, &long)]).0, PUBLIC_ORIGIN_VAR);
    let label = format!("{}.", "a".repeat(63));
    let host = format!("{}example.com", label.repeat(4));
    assert!(host.len() > 253);
    let too_long = format!("https://{host}");
    assert_eq!(
        rejected(&[(PUBLIC_ORIGIN_VAR, &too_long)]).0,
        PUBLIC_ORIGIN_VAR
    );
    let fits = format!("https://{}.example.com", "a".repeat(63));
    assert!(origin(&fits).unwrap().is_some());
    let edge = format!(
        "https://{}example.com",
        format!("{}.", "a".repeat(60)).repeat(4)
    );
    assert_eq!(edge.len() - "https://".len(), 255);
    assert_eq!(rejected(&[(PUBLIC_ORIGIN_VAR, &edge)]).0, PUBLIC_ORIGIN_VAR);
    let at_limit = format!(
        "https://{}ample.com",
        format!("{}.", "a".repeat(60)).repeat(4)
    );
    assert_eq!(at_limit.len() - "https://".len(), 253);
    assert!(origin(&at_limit).unwrap().is_some());
}

#[test]
fn r1_the_rp_id_may_be_the_host_or_a_registrable_suffix() {
    let base = (PUBLIC_ORIGIN_VAR, "https://app.example.com");
    let parsed = load(&[base, (RP_ID_VAR, "example.com")]).unwrap();
    assert_eq!(
        parsed,
        Some(settings("https://app.example.com", "example.com"))
    );
    let parsed = load(&[base, (RP_ID_VAR, "App.Example.COM")]).unwrap();
    assert_eq!(
        parsed,
        Some(settings("https://app.example.com", "app.example.com"))
    );
    let parsed = load(&[base, (RP_ID_VAR, "  ")]).unwrap();
    assert_eq!(
        parsed,
        Some(settings("https://app.example.com", "app.example.com"))
    );
    let local = (PUBLIC_ORIGIN_VAR, "http://localhost:5180");
    let parsed = load(&[local, (RP_ID_VAR, "localhost")]).unwrap();
    assert_eq!(parsed, Some(settings("http://localhost:5180", "localhost")));
    for value in [
        "com",
        "evil.example.net",
        "pp.example.com",
        "other.app.example.com",
        ".example.com",
        "example.com.",
    ] {
        let (var, shown) = rejected(&[base, (RP_ID_VAR, value)]);
        assert_eq!((var, shown.as_str()), (RP_ID_VAR, value));
    }
    let (var, _) = rejected(&[local, (RP_ID_VAR, "example.com")]);
    assert_eq!(var, RP_ID_VAR);
}

#[test]
fn r1_the_rp_name_is_the_given_app_name() {
    let parsed = WebauthnSettings::parse("https://app.example.com", None, "Harbor Books").unwrap();
    assert_eq!(parsed.rp_name, "Harbor Books");
}

#[test]
fn r1_an_unset_origin_means_no_passkeys() {
    assert_eq!(load(&[]).unwrap(), None);
    assert_eq!(origin("").unwrap(), None);
    assert_eq!(origin("   ").unwrap(), None);
    assert_eq!(load(&[(RP_ID_VAR, "example.com")]).unwrap(), None);
    let settings = Settings::from_lookup(&lookup(&[])).unwrap();
    assert_eq!(settings.webauthn, None);
}

#[test]
fn r1_the_repository_env_example_documents_both_variables() {
    let text = include_str!("../../../../.env.example");
    assert!(text.contains("\nAPP_PUBLIC_ORIGIN="));
    assert!(text.contains("\nAPP_WEBAUTHN_RP_ID="));
    assert!(text.contains("http://localhost:5180"));
}
