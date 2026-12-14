#![cfg(test)]

use std::path::PathBuf;
use std::sync::Arc;

use auth::breach::sha1_hex;
use auth::codes::{PASSWORD_BREACHED, PASSWORD_CONTEXT, PASSWORD_LENGTH, PASSWORD_PATTERN};
use auth::screening::{MIN_CONTEXT_CHARS, contains_context, context_words, is_simple_pattern};
use auth::{BreachList, PasswordContext, PasswordPolicy};
use kernel::FieldError;
use uuid::Uuid;

const LISTED: [&str; 4] = [
    "Ledger Lane rocks 1",
    "aaaaaaaaaaaa",
    "short1",
    "Marieke vault 2026",
];

struct ListFile(PathBuf);

impl Drop for ListFile {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_file(&self.0) {
            eprintln!("cannot remove {}: {error}", self.0.display());
        }
    }
}

fn listed_policy() -> (ListFile, PasswordPolicy) {
    let mut hashes: Vec<String> = LISTED
        .iter()
        .map(|p| String::from_utf8(sha1_hex(p).to_vec()).unwrap())
        .collect();
    hashes.sort();
    let text: String = hashes.iter().map(|h| format!("{h}:5\n")).collect();
    let path = std::env::temp_dir().join(format!("screening-{}.txt", Uuid::new_v4()));
    std::fs::write(&path, text).unwrap();
    let list = BreachList::open(&path).unwrap();
    let policy = PasswordPolicy::new("Ledger Lane", Some(Arc::new(list)));
    (ListFile(path), policy)
}

fn context() -> PasswordContext {
    PasswordContext {
        email: " Ann.de-Vries@Example.com ".into(),
        display_name: "Marieke Kaas".into(),
        organization_names: vec!["Fictional Works BV".into(), "Café Émile".into()],
    }
}

async fn code(policy: &PasswordPolicy, password: &str) -> Option<&'static str> {
    let result = policy.screen(password, &context()).await.unwrap();
    result.map(|error| {
        assert_eq!(error.field, "password");
        error.code.as_str()
    })
}

#[test]
fn the_default_policy_has_no_app_name_and_no_list() {
    let policy = PasswordPolicy::default();
    assert_eq!(policy.app_name, "");
    assert!(policy.breached.is_none());
    let named = PasswordPolicy::new("Ledger Lane", None);
    assert_eq!(named.app_name, "Ledger Lane");
    assert!(named.breached.is_none());
    assert_eq!(MIN_CONTEXT_CHARS, 4);
}

#[test]
fn repeated_characters_and_runs_are_patterns() {
    for password in [
        "a",
        "aaaaaaaaaaaa",
        "AaAaAaAaAaAa",
        "éééééééééééé",
        "############",
        "ab",
        "ba",
        "abcdefghijklm",
        "ABCDEFghijkl",
        "zyxwvutsrqpo",
        "0123456789",
        "9876543210",
        "456789",
        "zyx",
    ] {
        assert!(is_simple_pattern(password), "{password}");
    }
    for password in [
        "",
        "abcdefghijkm",
        "abcabcabcabc",
        "acegikmoqsuw",
        "!\"#$%&'()*+,-",
        "-,+*)('&%$#\"!",
        "abcdedcbaabc",
        "aaaaaaaaaaab",
        "0123456789ab",
        "xyz{|}~",
    ] {
        assert!(!is_simple_pattern(password), "{password}");
    }
}

#[test]
fn context_words_come_from_email_names_and_app() {
    let words = context_words(" Ledger Lane ", &context());
    let expected = [
        "ann.de-vries",
        "ledger lane",
        "vries",
        "marieke",
        "kaas",
        "fictional",
        "works",
        "café",
        "émile",
    ];
    assert_eq!(words, expected);
    let bare = PasswordContext {
        email: "a.b.c@example.com".into(),
        display_name: "Bo".into(),
        organization_names: Vec::new(),
    };
    assert_eq!(context_words("", &bare), ["a.b.c"]);
    let no_at = PasswordContext {
        email: "plainname".into(),
        ..PasswordContext::default()
    };
    assert_eq!(context_words("App", &no_at), ["plainname", "plainname"]);
    assert!(context_words("", &PasswordContext::default()).is_empty());
}

#[test]
fn pieces_under_four_characters_do_not_count() {
    let short = PasswordContext {
        email: "ann.bo@example.com".into(),
        display_name: "Ann Li".into(),
        organization_names: vec!["Acm BV".into()],
    };
    assert_eq!(context_words("Abc", &short), ["ann.bo"]);
    let four = PasswordContext {
        email: "ab@example.com".into(),
        display_name: "Kaas".into(),
        organization_names: Vec::new(),
    };
    assert_eq!(context_words("", &four), ["kaas"]);
}

#[test]
fn context_matching_is_case_insensitive_substring() {
    let words = vec!["kaas".to_string(), "émile".to_string()];
    assert!(contains_context("my KAAS shop!", &words));
    assert!(contains_context("ÉMILE was here", &words));
    assert!(!contains_context("cheese shop", &words));
    assert!(!contains_context("anything at all", &[]));
}

#[tokio::test]
async fn every_rule_has_its_code_and_message() {
    let (_file, policy) = listed_policy();
    let length = policy.screen("short1", &context()).await.unwrap();
    assert_eq!(
        length,
        Some(FieldError {
            field: "password".into(),
            code: PASSWORD_LENGTH,
            detail: None,
            message: "Password must be 12 to 128 characters".into(),
        })
    );
    let pattern = policy.screen("aaaaaaaaaaaa", &context()).await.unwrap();
    assert_eq!(
        pattern,
        Some(FieldError {
            field: "password".into(),
            code: PASSWORD_PATTERN,
            detail: None,
            message: "Password must not be one repeated character or a simple sequence".into(),
        })
    );
    let context_error = policy.screen("Marieke vault 2026", &context()).await;
    assert_eq!(
        context_error.unwrap(),
        Some(FieldError {
            field: "password".into(),
            code: PASSWORD_CONTEXT,
            detail: None,
            message: "Password must not contain your name, email, organization or the app name"
                .into(),
        })
    );
    let unlisted = PasswordPolicy::new("Other", policy.breached.clone());
    let breached = unlisted.screen("Ledger Lane rocks 1", &context()).await;
    assert_eq!(
        breached.unwrap(),
        Some(FieldError {
            field: "password".into(),
            code: PASSWORD_BREACHED,
            detail: None,
            message: "Password appears in a known data breach".into(),
        })
    );
    assert_eq!(code(&policy, "tidal copper lantern").await, None);
}

#[tokio::test]
async fn checks_run_in_order_length_pattern_context_breached() {
    let (_file, policy) = listed_policy();
    assert_eq!(code(&policy, "short1").await, Some("password_length"));
    assert_eq!(
        code(&policy, "aaaaaaaaaaaa").await,
        Some("password_pattern")
    );
    assert_eq!(
        code(&policy, "Marieke vault 2026").await,
        Some("password_context")
    );
    assert_eq!(
        code(&policy, "Ledger Lane rocks 1").await,
        Some("password_context")
    );
    let kaas = PasswordContext {
        display_name: "Aaaa".into(),
        ..context()
    };
    let pattern = policy.screen("aaaaaaaaaaaa", &kaas).await.unwrap();
    assert_eq!(pattern.map(|e| e.code.as_str()), Some("password_pattern"));
}

#[tokio::test]
async fn context_words_from_each_source_are_rejected() {
    let policy = PasswordPolicy::new("Ledger Lane", None);
    for password in [
        "x ann.de-vries x",
        "VRIES forever 99",
        "marieke-forever-1",
        "big kaas wheel 7",
        "fictional thing 8",
        "works of art 2026",
        "le café du coin",
        "émile et moi 22",
        "ledger lane!! 777",
    ] {
        assert_eq!(
            code(&policy, password).await,
            Some("password_context"),
            "{password}"
        );
    }
    for password in [
        "example domain 22",
        "ledger only 2026",
        "lane only 2026!!",
        "annie de bv 2026",
    ] {
        assert_eq!(code(&policy, password).await, None, "{password}");
    }
}

#[tokio::test]
async fn e3_without_a_list_a_listed_password_passes_other_checks() {
    let policy = PasswordPolicy::default();
    assert_eq!(policy.is_breached("Ledger Lane rocks 1").await, Ok(false));
    let result = policy.screen("Ledger Lane rocks 1", &context()).await;
    assert_eq!(result, Ok(None));
}
