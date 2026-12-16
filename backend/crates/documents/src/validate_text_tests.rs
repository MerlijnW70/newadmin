use kernel::Code;
use kernel::codes::{INVALID_DISCOUNT, INVALID_LENGTH};
use sqlx::types::Uuid;

use super::*;
use crate::codes::SUBJECT_SINGLE_LINE;

const EN: ClientInfo = ClientInfo {
    archived: false,
    document_locale: Locale::En,
};

fn header(subject: Option<&str>, intro: Option<&str>) -> HeaderInput {
    HeaderInput {
        client_id: Uuid::from_u128(7),
        locale: None,
        discount_basis_points: None,
        notes: None,
        buyer_reference: None,
        subject: subject.map(str::to_string),
        intro: intro.map(str::to_string),
    }
}

fn texts(subject: Option<&str>, intro: Option<&str>) -> (Option<String>, Option<String>) {
    let resolved = validate_header(None, &header(subject, intro), Some(EN)).unwrap();
    (resolved.subject, resolved.intro)
}

fn refused(input: HeaderInput) -> Vec<(String, Code, String)> {
    let Err(AppError::Validation { fields }) = normalize_header(&input) else {
        panic!("expected a validation error")
    };
    fields
        .into_iter()
        .map(|field| (field.field, field.code, field.message))
        .collect()
}

fn one(field: &str, code: Code, message: &str) -> Vec<(String, Code, String)> {
    vec![(field.to_string(), code, message.to_string())]
}

#[test]
fn limits_are_two_hundred_and_four_thousand() {
    assert_eq!(MAX_SUBJECT_CHARS, 200);
    assert_eq!(MAX_INTRO_CHARS, 4000);
}

#[test]
fn subjects_are_trimmed_blank_is_none_and_at_most_two_hundred() {
    assert_eq!(texts(None, None), (None, None));
    assert_eq!(texts(Some(""), Some("")), (None, None));
    assert_eq!(texts(Some("  \t "), Some(" \n ")), (None, None));
    let longest = "é".repeat(200);
    let padded = format!("  {longest} ");
    assert_eq!(texts(Some(&padded), None), (Some(longest), None));
    let too_long = header(Some(&"s".repeat(201)), None);
    let message = "A subject must be at most 200 characters";
    assert_eq!(refused(too_long), one("subject", INVALID_LENGTH, message));
}

#[test]
fn a_subject_is_one_line() {
    let message = "A subject is one line";
    for broken in ["Spring\ncampaign", "Spring\r\ncampaign", "Spring\rcampaign"] {
        let errors = refused(header(Some(broken), None));
        assert_eq!(
            errors,
            one("subject", SUBJECT_SINGLE_LINE, message),
            "{broken:?}"
        );
    }
    let edges = texts(Some("\n Spring campaign \r\n"), None);
    assert_eq!(edges, (Some("Spring campaign".into()), None));
}

#[test]
fn intros_keep_inner_line_breaks_and_are_at_most_four_thousand() {
    let found = texts(None, Some("  Regel één\nRegel twee  "));
    assert_eq!(found, (None, Some("Regel één\nRegel twee".into())));
    let longest = "i".repeat(4000);
    let padded = format!("\n{longest}\n");
    assert_eq!(texts(None, Some(&padded)), (None, Some(longest)));
    let message = "An intro must be at most 4000 characters";
    let errors = refused(header(None, Some(&"i".repeat(4001))));
    assert_eq!(errors, one("intro", INVALID_LENGTH, message));
}

#[test]
fn text_errors_are_collected_after_the_other_header_errors() {
    let mut input = header(Some(&"s".repeat(201)), Some(&"i".repeat(4001)));
    input.discount_basis_points = Some(10_001);
    let codes: Vec<(String, Code)> = refused(input)
        .into_iter()
        .map(|(field, code, _)| (field, code))
        .collect();
    let expected = vec![
        ("discount_basis_points".to_string(), INVALID_DISCOUNT),
        ("subject".to_string(), INVALID_LENGTH),
        ("intro".to_string(), INVALID_LENGTH),
    ];
    assert_eq!(codes, expected);
    let both = refused(header(Some("a\nb"), Some(&"i".repeat(4001))));
    let fields: Vec<&str> = both.iter().map(|(field, _, _)| field.as_str()).collect();
    assert_eq!(fields, ["subject", "intro"]);
}

#[test]
fn normalized_headers_carry_both_texts() {
    let valid = normalize_header(&header(Some(" Spring "), Some(" Hello\nthere "))).unwrap();
    assert_eq!(valid.subject.as_deref(), Some("Spring"));
    assert_eq!(valid.intro.as_deref(), Some("Hello\nthere"));
    let blank = normalize_header(&header(Some(" "), Some(""))).unwrap();
    assert_eq!((blank.subject, blank.intro), (None, None));
}

#[test]
fn missing_texts_deserialize_as_none() {
    let raw = serde_json::json!({ "client_id": Uuid::from_u128(7) });
    let input: HeaderInput = serde_json::from_value(raw).unwrap();
    assert_eq!(input, header(None, None));
}
