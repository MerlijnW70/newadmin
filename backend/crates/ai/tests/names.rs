#![cfg(test)]

use std::collections::BTreeSet;

use ai::demo::{DEMO_TEXT_EN, DEMO_TEXT_NL, demo_text};
use ai::prompt::{locale_name, locale_of};
use ai::{
    DemoProvider, Message, MessagesRequest, Mode, PromptContext, Provider, from_api, system_prompt,
    to_api,
};
use kernel::Locale;
use serde_json::json;
use tools::registry;

fn context(locale: Locale) -> PromptContext {
    PromptContext {
        organization: "Fictional Ledger BV".into(),
        date: "2026-03-14".into(),
        locale,
        document: None,
    }
}

#[test]
fn r5_dots_become_underscores_and_back() {
    assert_eq!(to_api("clients.create"), "clients_create");
    assert_eq!(from_api("clients_create"), Some("clients.create"));
    assert_eq!(
        from_api("documents_update_header"),
        Some("documents.update_header")
    );
    for unknown in ["clients.create", "clients_destroy", "", "clients"] {
        assert_eq!(from_api(unknown), None, "{unknown}");
    }
}

#[test]
fn r5_every_registry_name_maps_to_a_valid_unique_api_name() {
    let mut seen = BTreeSet::new();
    for spec in registry() {
        let api = to_api(spec.name);
        assert!((1..=64).contains(&api.len()), "{api}");
        let allowed = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        assert!(api.chars().all(allowed), "{api}");
        assert!(seen.insert(api.clone()), "duplicate {api}");
        assert_eq!(from_api(&api), Some(spec.name));
    }
    assert_eq!(seen.len(), registry().len());
}

#[test]
fn r6_prompt_states_the_organization_date_and_locale() {
    let text = system_prompt(&context(Locale::Nl));
    assert!(text.contains("organization Fictional Ledger BV"), "{text}");
    assert!(text.contains("Today's date is 2026-03-14."), "{text}");
    assert!(text.contains("Reply in Dutch."), "{text}");
    assert!(text.lines().any(|line| line == "locale: nl"), "{text}");
    assert!(text.contains("Write tools are never executed directly."));
    assert!(text.contains("Read tools run immediately"));
    assert!(text.contains("{\"$step\": n, \"$pointer\": \"/id\"}"));
    assert!(text.contains("Step numbers start at 0"));
    assert!(text.contains("Never claim that a change has been made."));
    assert!(!text.contains("## Document in context"));
    let english = system_prompt(&context(Locale::En));
    assert!(english.contains("Reply in English."));
    assert!(english.lines().any(|line| line == "locale: en"));
    assert_eq!(locale_of(&english), Some(Locale::En));
    assert_eq!(locale_of(&text), Some(Locale::Nl));
}

#[test]
fn r6_document_json_is_appended_under_a_heading() {
    let mut ctx = context(Locale::En);
    let document = json!({ "id": "d1", "number": "F-2026-0007", "lines": [] });
    ctx.document = Some(document.clone());
    let text = system_prompt(&ctx);
    let tail = format!("## Document in context\n{document}\n");
    assert!(text.ends_with(&tail), "{text}");
}

#[test]
fn r6_locale_names_and_markers() {
    assert_eq!(locale_name(Locale::Nl), "Dutch");
    assert_eq!(locale_name(Locale::En), "English");
    assert_eq!(locale_of("intro\n  locale: nl  \nrest"), Some(Locale::Nl));
    assert_eq!(locale_of("locale: fr"), None);
    assert_eq!(locale_of("no marker"), None);
}

#[tokio::test]
async fn r4_demo_answers_per_locale_without_tools() {
    assert_eq!(demo_text("locale: nl"), DEMO_TEXT_NL);
    assert_eq!(demo_text("locale: en"), DEMO_TEXT_EN);
    assert_eq!(demo_text(""), DEMO_TEXT_EN);
    assert_eq!(
        DEMO_TEXT_NL,
        "De AI draait in demomodus: er is geen API-sleutel ingesteld. Er is niets gewijzigd."
    );
    assert_eq!(
        DEMO_TEXT_EN,
        "The AI is running in demo mode: no API key is configured. Nothing was changed."
    );
    let demo = DemoProvider;
    assert_eq!(demo.mode(), Mode::Demo);
    assert_eq!(demo.model(), "demo");
    let request = MessagesRequest {
        model: "demo".into(),
        max_tokens: 1024,
        system: system_prompt(&context(Locale::Nl)),
        messages: vec![Message {
            role: "user".into(),
            content: vec![json!({ "type": "text", "text": "Hallo" })],
        }],
        tools: Vec::new(),
    };
    let response = demo.complete(&request).await.unwrap();
    assert_eq!(
        response.content,
        vec![json!({ "type": "text", "text": DEMO_TEXT_NL })]
    );
    assert_eq!(response.stop_reason, "end_turn");
    assert_eq!(response.usage, ai::Usage::default());
    assert_eq!(serde_json::to_value(Mode::Live).unwrap(), "live");
    assert_eq!(serde_json::to_value(Mode::Demo).unwrap(), "demo");
    assert_eq!((Mode::Live.as_str(), Mode::Demo.as_str()), ("live", "demo"));
}
