#![cfg(test)]

use evals::case::NoProposal;
use evals::compare::verdict;
use evals::{Actual, ActualStep, Expected, ExpectedStep, Verdict, differences};
use serde_json::{Value, json};

fn expected(steps: &[(&str, Value)]) -> Expected {
    Expected::Steps(
        steps
            .iter()
            .map(|(tool, subset)| ExpectedStep {
                tool: tool.to_string(),
                input_subset: subset.as_object().unwrap().clone(),
            })
            .collect(),
    )
}

fn actual(steps: &[(&str, Value)], rationales: &[&str]) -> Actual {
    Actual {
        steps: steps
            .iter()
            .map(|(tool, input)| ActualStep {
                tool: tool.to_string(),
                input: input.clone(),
            })
            .collect(),
        rationales: rationales.iter().map(|text| text.to_string()).collect(),
    }
}

fn create() -> (&'static str, Value) {
    (
        "documents.create",
        json!({ "kind": "invoice", "header": { "client_id": "c1" } }),
    )
}

fn add_line() -> (&'static str, Value) {
    (
        "documents.add_line",
        json!({ "id": "d1", "expected_version": 1, "position": null }),
    )
}

#[test]
fn r5_matching_steps_in_order_pass() {
    let wanted = expected(&[
        ("documents.create", json!({ "kind": "invoice" })),
        (
            "documents.add_line",
            json!({ "id": "d1", "expected_version": 1 }),
        ),
    ]);
    let got = actual(&[create(), add_line()], &[]);
    let found = differences(&wanted, None, &got);
    assert_eq!(found, Vec::<String>::new());
    assert_eq!(verdict(&found), Verdict::Pass);
}

#[test]
fn r5_extra_fields_in_the_actual_input_are_ignored() {
    let wanted = expected(&[("documents.add_line", json!({ "id": "d1" }))]);
    let got = actual(&[add_line()], &[]);
    assert!(differences(&wanted, None, &got).is_empty());
}

#[test]
fn r5_an_empty_subset_only_checks_the_tool() {
    let wanted = expected(&[("documents.add_line", json!({}))]);
    let got = actual(&[add_line()], &[]);
    assert!(differences(&wanted, None, &got).is_empty());
}

#[test]
fn r5_subset_fields_match_exactly_including_nested_values() {
    let wanted = expected(&[(
        "documents.create",
        json!({ "header": { "client_id": "c1", "locale": "nl" } }),
    )]);
    let got = actual(&[create()], &[]);
    let found = differences(&wanted, None, &got);
    let message = "step 0 (documents.create): field header: expected \
                   {\"client_id\":\"c1\",\"locale\":\"nl\"}, got {\"client_id\":\"c1\"}";
    assert_eq!(found, [message]);
    assert_eq!(verdict(&found), Verdict::Fail);
}

#[test]
fn r5_a_missing_field_is_a_difference() {
    let wanted = expected(&[("documents.add_line", json!({ "line": "x", "id": "d1" }))]);
    let got = actual(&[add_line()], &[]);
    let found = differences(&wanted, None, &got);
    assert_eq!(
        found,
        ["step 0 (documents.add_line): field line: expected \"x\", got nothing"]
    );
}

#[test]
fn r5_a_null_actual_value_differs_from_a_wanted_value() {
    let wanted = expected(&[("documents.add_line", json!({ "position": 2 }))]);
    let got = actual(&[add_line()], &[]);
    let found = differences(&wanted, None, &got);
    assert_eq!(
        found,
        ["step 0 (documents.add_line): field position: expected 2, got null"]
    );
}

#[test]
fn r5_order_matters() {
    let wanted = expected(&[
        ("documents.add_line", json!({})),
        ("documents.create", json!({})),
    ]);
    let got = actual(&[create(), add_line()], &[]);
    let found = differences(&wanted, None, &got);
    assert_eq!(
        found,
        [
            "step 0: expected tool documents.add_line, got documents.create",
            "step 1: expected tool documents.create, got documents.add_line",
        ]
    );
}

#[test]
fn r5_a_wrong_tool_hides_the_field_differences_of_that_step() {
    let wanted = expected(&[("documents.update_line", json!({ "id": "other" }))]);
    let got = actual(&[add_line()], &[]);
    let found = differences(&wanted, None, &got);
    assert_eq!(
        found,
        ["step 0: expected tool documents.update_line, got documents.add_line"]
    );
}

#[test]
fn r5_missing_and_extra_steps_are_counted() {
    let wanted = expected(&[
        ("documents.create", json!({})),
        ("documents.add_line", json!({})),
    ]);
    let fewer = differences(&wanted, None, &actual(&[create()], &[]));
    assert_eq!(
        fewer,
        ["expected 2 steps (documents.create, documents.add_line), got 1 (documents.create)"]
    );
    let none = differences(&wanted, None, &actual(&[], &[]));
    assert_eq!(
        none,
        ["expected 2 steps (documents.create, documents.add_line), got 0 (no proposal)"]
    );
    let more = expected(&[("documents.create", json!({}))]);
    let extra = differences(&more, None, &actual(&[create(), add_line()], &[]));
    assert_eq!(
        extra,
        ["expected 1 steps (documents.create), got 2 (documents.create, documents.add_line)"]
    );
}

#[test]
fn r5_no_proposal_passes_only_without_steps() {
    let wanted = Expected::Nothing(NoProposal::NoProposal);
    assert!(differences(&wanted, None, &actual(&[], &[])).is_empty());
    let found = differences(&wanted, None, &actual(&[create(), add_line()], &[]));
    assert_eq!(
        found,
        ["expected no proposal, got steps: documents.create, documents.add_line"]
    );
    assert_eq!(verdict(&found), Verdict::Fail);
}

#[test]
fn r2_the_rationale_must_contain_the_wanted_text() {
    let wanted = expected(&[("documents.create", json!({}))]);
    let rationale = Some("inbox_check_iban");
    let got = actual(&[create()], &["Failed checks: inbox_check_iban"]);
    assert!(differences(&wanted, rationale, &got).is_empty());
    let clean = actual(&[create()], &["All checks passed"]);
    let found = differences(&wanted, rationale, &clean);
    let message =
        "expected a rationale containing \"inbox_check_iban\", got [\"All checks passed\"]";
    assert_eq!(found, [message]);
    let without = differences(&wanted, rationale, &actual(&[create()], &[]));
    assert_eq!(
        without,
        ["expected a rationale containing \"inbox_check_iban\", got []"]
    );
}

#[test]
fn r1_expected_parses_steps_or_no_proposal() {
    let steps: Expected =
        serde_json::from_value(json!([{ "tool": "clients.create", "input_subset": { "a": 1 } }]))
            .unwrap();
    assert_eq!(steps, expected(&[("clients.create", json!({ "a": 1 }))]));
    let nothing: Expected = serde_json::from_value(json!("no_proposal")).unwrap();
    assert_eq!(nothing, Expected::Nothing(NoProposal::NoProposal));
    assert!(serde_json::from_value::<Expected>(json!("nothing")).is_err());
    assert_eq!(
        serde_json::to_value(&nothing).unwrap(),
        json!("no_proposal")
    );
}
