#![cfg(test)]

use std::path::PathBuf;

use config::peppol::{DIR_VAR, MODE_VAR};
use config::{ConfigError, PeppolSettings, Settings};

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

fn parse(pairs: &[(&str, &str)]) -> Result<PeppolSettings, ConfigError> {
    PeppolSettings::from_lookup(&lookup(pairs))
}

fn refused(pairs: &[(&str, &str)]) -> (&'static str, String, String) {
    match parse(pairs) {
        Err(ConfigError::InvalidVar { var, value, reason }) => (var, value, reason),
        other => unreachable!("unexpected {other:?}"),
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("peppol-config-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn r3_the_variables_have_their_names() {
    assert_eq!([MODE_VAR, DIR_VAR], ["APP_PEPPOL_MODE", "APP_PEPPOL_DIR"]);
}

#[test]
fn r3_disabled_is_the_default() {
    assert_eq!(parse(&[]).unwrap(), PeppolSettings::Disabled);
    assert_eq!(PeppolSettings::default(), PeppolSettings::Disabled);
    let explicit = parse(&[(MODE_VAR, "disabled"), (DIR_VAR, "/nowhere")]);
    assert_eq!(explicit.unwrap(), PeppolSettings::Disabled);
    let settings = Settings::from_lookup(&lookup(&[])).unwrap();
    assert_eq!(settings.peppol, PeppolSettings::Disabled);
}

#[test]
fn r3_file_mode_uses_an_existing_directory() {
    let dir = scratch("ok");
    let text = dir.to_str().unwrap();
    let settings = parse(&[(MODE_VAR, "file"), (DIR_VAR, text)]).unwrap();
    assert_eq!(settings, PeppolSettings::File(dir.clone()));
    let all = Settings::from_lookup(&lookup(&[(MODE_VAR, "file"), (DIR_VAR, text)]));
    assert_eq!(all.unwrap().peppol, PeppolSettings::File(dir.clone()));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn r3_file_mode_needs_the_directory() {
    let required = "is required when APP_PEPPOL_MODE is file".to_string();
    let expected = (DIR_VAR, String::new(), required);
    assert_eq!(refused(&[(MODE_VAR, "file")]), expected);
    assert_eq!(refused(&[(MODE_VAR, "file"), (DIR_VAR, "")]), expected);
    let dir = scratch("gone");
    let missing = dir.join("absent");
    let missing = missing.to_str().unwrap();
    let existing = "must be an existing directory".to_string();
    let refusal = refused(&[(MODE_VAR, "file"), (DIR_VAR, missing)]);
    assert_eq!(refusal, (DIR_VAR, missing.to_string(), existing.clone()));
    let file = dir.join("plain.txt");
    std::fs::write(&file, "x").unwrap();
    let file = file.to_str().unwrap();
    let refusal = refused(&[(MODE_VAR, "file"), (DIR_VAR, file)]);
    assert_eq!(refusal, (DIR_VAR, file.to_string(), existing));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn r3_unknown_modes_are_refused() {
    for mode in ["", "File", "http", "memory"] {
        let reason = "must be disabled or file".to_string();
        assert_eq!(
            refused(&[(MODE_VAR, mode)]),
            (MODE_VAR, mode.into(), reason)
        );
    }
    let error = Settings::from_lookup(&lookup(&[(MODE_VAR, "smtp")])).unwrap_err();
    assert!(error.to_string().contains("APP_PEPPOL_MODE"), "{error}");
}
