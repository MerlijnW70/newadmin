#![cfg(test)]

use extraction::parse::{NO_TOOL_CALL, hard_reason};
use extraction::{Parsed, TOOL_NAME, parse};
use inbox::checks::{IBAN, LINE_SUM, PAYABLE, TAX_SUM};
use inbox::{DocumentFields, ReadLine};
use kernel::AppError;
use serde_json::{Value, json};

fn input() -> Value {
    json!({
        "kind": "credit_note",
        "number": "SUP-2026-0302",
        "issue_date": "2026-05-04",
        "currency": "EUR",
        "supplier_name": "Fictional Ink BV",
        "lines": [{ "description": "Fictional ink", "quantity": "2", "line_extension_cents": 5000 }],
        "line_extension_cents": 5000,
        "tax_exclusive_cents": 5000,
        "tax_cents": 1050,
        "tax_inclusive_cents": 6050,
        "payable_cents": 6050,
    })
}

fn expected() -> DocumentFields {
    DocumentFields {
        kind: "credit_note".into(),
        number: "SUP-2026-0302".into(),
        issue_date: "2026-05-04".into(),
        due_date: None,
        currency: "EUR".into(),
        supplier_name: "Fictional Ink BV".into(),
        supplier_vat: None,
        supplier_coc: None,
        payee_iban: None,
        lines: vec![ReadLine {
            description: "Fictional ink".into(),
            quantity: "2".into(),
            line_extension_cents: 5000,
        }],
        line_extension_cents: 5000,
        tax_exclusive_cents: 5000,
        tax_cents: 1050,
        tax_inclusive_cents: 6050,
        payable_cents: 6050,
    }
}

fn call(name: &str, input: Value) -> Value {
    json!({ "type": "tool_use", "id": "toolu_1", "name": name, "input": input })
}

fn invalid(parsed: Parsed) -> String {
    match parsed {
        Parsed::Invalid(reason) => reason,
        other => unreachable!("expected invalid, got {other:?}"),
    }
}

#[test]
fn r4_a_valid_call_gives_its_fields_and_no_failures() {
    let content = [
        json!({ "type": "text", "text": "Reading." }),
        call(TOOL_NAME, input()),
    ];
    let parsed = parse(&content);
    let fields = Box::new(expected());
    let failures = Vec::new();
    assert_eq!(parsed, Parsed::Valid { fields, failures });
    assert_eq!(TOOL_NAME, "record_fields");
}

#[test]
fn r4_the_first_record_fields_call_is_taken() {
    let mut second = input();
    second["number"] = json!("SUP-OTHER");
    let content = [
        call("other_tool", json!({ "number": "x" })),
        json!({ "type": "text", "name": TOOL_NAME, "input": second }),
        call(TOOL_NAME, input()),
        call(TOOL_NAME, second),
    ];
    let Parsed::Valid { fields, .. } = parse(&content) else {
        unreachable!("expected valid");
    };
    assert_eq!(fields.number, "SUP-2026-0302");
}

#[test]
fn r4_a_missing_tool_call_is_invalid() {
    assert_eq!(NO_TOOL_CALL, "no record_fields tool call");
    assert_eq!(invalid(parse(&[])), NO_TOOL_CALL);
    let content = [
        json!({ "type": "text", "text": "No idea." }),
        call("record_other", input()),
    ];
    assert_eq!(invalid(parse(&content)), NO_TOOL_CALL);
}

#[test]
fn r4_bad_json_is_invalid() {
    let mut missing = input();
    missing.as_object_mut().unwrap().remove("number");
    let reason = invalid(parse(&[call(TOOL_NAME, missing)]));
    assert_eq!(reason, "bad JSON: missing field `number`");
    let reason = invalid(parse(&[call(TOOL_NAME, json!("not an object"))]));
    assert!(
        reason.starts_with("bad JSON: invalid type: string"),
        "{reason}"
    );
}

#[test]
fn e1_decimal_or_string_amounts_are_invalid_and_never_coerced() {
    for amount in [json!(6050.5), json!("6050"), json!(6050.0), json!("60.50")] {
        let mut changed = input();
        changed["payable_cents"] = amount.clone();
        let reason = invalid(parse(&[call(TOOL_NAME, changed)]));
        assert!(
            reason.starts_with("bad JSON: invalid type: "),
            "{amount}: {reason}"
        );
    }
    let mut line = input();
    line["lines"][0]["line_extension_cents"] = json!(50.25);
    let reason = invalid(parse(&[call(TOOL_NAME, line)]));
    assert!(reason.starts_with("bad JSON: invalid type: "), "{reason}");
}

#[test]
fn r4_a_hard_failure_is_invalid_and_names_the_fields() {
    let mut changed = input();
    changed["kind"] = json!("receipt");
    changed["issue_date"] = json!("04-05-2026");
    let reason = invalid(parse(&[call(TOOL_NAME, changed)]));
    let expected = "hard validation failed: kind invalid_kind, issue_date invalid_date";
    assert_eq!(reason, expected);
}

#[test]
fn r4_other_errors_keep_their_text() {
    assert_eq!(hard_reason(&AppError::NotFound), "not found");
}

#[test]
fn r4_soft_failures_are_kept_with_the_fields() {
    let mut changed = input();
    changed["line_extension_cents"] = json!(5001);
    changed["tax_cents"] = json!(1000);
    changed["payable_cents"] = json!(9999);
    changed["payee_iban"] = json!("DE89370400440532013001");
    let Parsed::Valid { fields, failures } = parse(&[call(TOOL_NAME, changed)]) else {
        unreachable!("expected valid");
    };
    assert_eq!(failures, [LINE_SUM, TAX_SUM, PAYABLE, IBAN]);
    assert_eq!(fields.payable_cents, 9999);
    assert_eq!(fields.payee_iban.as_deref(), Some("DE89370400440532013001"));
}
