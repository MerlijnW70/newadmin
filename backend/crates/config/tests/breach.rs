#![cfg(test)]

use std::path::PathBuf;

use config::Settings;
use config::breach::{BREACHED_PASSWORDS_VAR, breached_passwords};

fn lookup(value: Option<&str>) -> impl Fn(&str) -> Option<String> {
    let value = value.map(str::to_string);
    move |name: &str| {
        if name == BREACHED_PASSWORDS_VAR {
            value.clone()
        } else {
            None
        }
    }
}

#[test]
fn the_variable_has_its_name() {
    assert_eq!(BREACHED_PASSWORDS_VAR, "APP_BREACHED_PASSWORDS_FILE");
}

#[test]
fn unset_or_blank_disables_the_list() {
    assert_eq!(breached_passwords(&lookup(None)), None);
    assert_eq!(breached_passwords(&lookup(Some(""))), None);
    assert_eq!(breached_passwords(&lookup(Some("  \t "))), None);
}

#[test]
fn a_set_path_is_trimmed_and_kept() {
    assert_eq!(
        breached_passwords(&lookup(Some("data/pwned.txt"))),
        Some(PathBuf::from("data/pwned.txt"))
    );
    assert_eq!(
        breached_passwords(&lookup(Some(" /srv/lists/pwned-sha1.txt "))),
        Some(PathBuf::from("/srv/lists/pwned-sha1.txt"))
    );
}

#[test]
fn settings_carry_the_path_without_checking_the_file() {
    let missing = "does/not/exist/pwned.txt";
    let settings = Settings::from_lookup(&lookup(Some(missing))).unwrap();
    assert_eq!(settings.breached_passwords, Some(PathBuf::from(missing)));
    let settings = Settings::from_lookup(&lookup(None)).unwrap();
    assert_eq!(settings.breached_passwords, None);
}

#[test]
fn the_example_environment_documents_the_variable() {
    let text = include_str!("../../../../.env.example");
    let line = text
        .lines()
        .find(|line| line.starts_with("APP_BREACHED_PASSWORDS_FILE="))
        .unwrap();
    assert_eq!(line, "APP_BREACHED_PASSWORDS_FILE=");
    assert!(text.contains("SHA-1"));
    assert!(text.contains("HIBP"));
}
