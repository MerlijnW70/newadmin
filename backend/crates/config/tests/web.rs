#![cfg(test)]

use std::path::PathBuf;

use config::web::DIST_DIR_VAR;
use config::{Settings, WebSettings};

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

fn dist_dir(pairs: &[(&str, &str)]) -> Option<PathBuf> {
    WebSettings::from_lookup(&lookup(pairs)).dist_dir
}

#[test]
fn r7_the_variable_has_its_name() {
    assert_eq!(DIST_DIR_VAR, "APP_WEB_DIST_DIR");
}

#[test]
fn r7_a_set_dist_dir_is_parsed_and_trimmed() {
    assert_eq!(
        dist_dir(&[(DIST_DIR_VAR, "apps/web/dist")]),
        Some(PathBuf::from("apps/web/dist"))
    );
    assert_eq!(
        dist_dir(&[(DIST_DIR_VAR, "  /srv/app/dist \n")]),
        Some(PathBuf::from("/srv/app/dist"))
    );
}

#[test]
fn r7_an_unset_or_empty_dist_dir_means_no_serving() {
    assert_eq!(dist_dir(&[]), None);
    assert_eq!(dist_dir(&[(DIST_DIR_VAR, "")]), None);
    assert_eq!(dist_dir(&[(DIST_DIR_VAR, "   ")]), None);
    assert_eq!(WebSettings::default(), WebSettings { dist_dir: None });
}

#[test]
fn r7_settings_carry_the_web_settings() {
    let settings = Settings::from_lookup(&lookup(&[(DIST_DIR_VAR, "dist")])).unwrap();
    assert_eq!(settings.web.dist_dir, Some(PathBuf::from("dist")));
    let defaults = Settings::from_lookup(&lookup(&[])).unwrap();
    assert_eq!(defaults.web, WebSettings::default());
}

#[test]
fn r7_the_repository_env_example_documents_the_variable() {
    let text = include_str!("../../../../.env.example");
    assert!(text.contains("\nAPP_WEB_DIST_DIR=\n"));
}
