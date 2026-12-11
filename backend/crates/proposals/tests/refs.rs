#![cfg(test)]

use kernel::AppError;
use proposals::refs::{Reference, reference, references_are_valid, resolve};
use serde_json::{Value, json};

fn r(step: Value, pointer: Value) -> Value {
    json!({ "$step": step, "$pointer": pointer })
}

#[test]
fn backward_references_with_a_slash_or_empty_pointer_are_valid() {
    assert!(references_are_valid(&r(json!(0), json!("/id")), 1));
    assert!(references_are_valid(&r(json!(1), json!("")), 2));
    assert!(references_are_valid(&r(json!(0), json!("/a/0")), 3));
    let nested = json!({ "a": [1, { "b": r(json!(0), json!("/id")) }], "c": "x" });
    assert!(references_are_valid(&nested, 1));
    assert!(references_are_valid(
        &json!({ "plain": [1, "two", null] }),
        0
    ));
}

#[test]
fn forward_and_self_references_are_invalid() {
    assert!(!references_are_valid(&r(json!(1), json!("/id")), 1));
    assert!(!references_are_valid(&r(json!(2), json!("/id")), 1));
    assert!(!references_are_valid(&r(json!(0), json!("/id")), 0));
    let nested = json!({ "a": [{ "b": r(json!(3), json!("/id")) }] });
    assert!(!references_are_valid(&nested, 2));
    let in_array = json!([r(json!(5), json!("/id"))]);
    assert!(!references_are_valid(&in_array, 2));
}

#[test]
fn negative_or_non_integer_steps_and_bad_pointers_are_invalid() {
    for step in [json!(-1), json!(0.5), json!(1.0), json!("0"), json!(null)] {
        assert!(
            !references_are_valid(&r(step.clone(), json!("/id")), 3),
            "{step}"
        );
    }
    for pointer in [json!("id"), json!("~/id"), json!(1), json!(null)] {
        assert!(
            !references_are_valid(&r(json!(0), pointer.clone()), 3),
            "{pointer}"
        );
    }
    let invalid = r(json!(-1), json!("/id"));
    assert_eq!(
        reference(invalid.as_object().unwrap()),
        Some(Reference::Invalid)
    );
}

#[test]
fn only_an_object_with_exactly_the_two_keys_is_a_reference() {
    let plain = json!({ "$step": 9, "$pointer": "bad", "note": "kept" });
    assert_eq!(reference(plain.as_object().unwrap()), None);
    assert!(references_are_valid(&plain, 0));
    let step_only = json!({ "$step": 9 });
    assert_eq!(reference(step_only.as_object().unwrap()), None);
    let other = json!({ "$step": 9, "other": "/x" });
    assert_eq!(reference(other.as_object().unwrap()), None);
    let valid = r(json!(2), json!("/x"));
    let expected = Reference::Valid {
        step: 2,
        pointer: "/x",
    };
    assert_eq!(reference(valid.as_object().unwrap()), Some(expected));
}

#[test]
fn references_resolve_inside_arrays_and_objects() {
    let outputs = [
        json!({ "id": "c-1", "tags": ["a", "b"] }),
        json!({ "id": "d-1", "version": 3 }),
    ];
    let input = json!({
        "id": r(json!(1), json!("/id")),
        "expected_version": r(json!(1), json!("/version")),
        "list": [r(json!(0), json!("/tags/1")), 7, { "deep": r(json!(0), json!("")) }],
        "text": "same",
    });
    let expected = json!({
        "id": "d-1",
        "expected_version": 3,
        "list": ["b", 7, { "deep": outputs[0] }],
        "text": "same",
    });
    assert_eq!(resolve(&input, &outputs).unwrap(), expected);
}

#[test]
fn a_missing_pointer_or_step_does_not_resolve() {
    let outputs = [json!({ "id": "c-1" })];
    for input in [
        r(json!(0), json!("/nope")),
        json!([r(json!(1), json!("/id"))]),
        json!({ "a": r(json!(0), json!("/id/x")) }),
    ] {
        let error = resolve(&input, &outputs).unwrap_err();
        assert_eq!(error.code(), "invalid_step_reference", "{input}");
        assert_eq!(error.status_code(), 400);
    }
    let invalid = resolve(&r(json!(-1), json!("/id")), &outputs).unwrap_err();
    assert_eq!(invalid.code(), "invalid_step_reference");
    let error = resolve(&r(json!(0), json!("/nope")), &outputs).unwrap_err();
    assert!(matches!(&error, AppError::BadRequest { message, .. } if message.contains("/nope")));
}

#[test]
fn a_plain_object_with_step_and_other_keys_is_left_unchanged() {
    let outputs = [json!({ "id": "c-1" })];
    let plain = json!({ "$step": 0, "$pointer": "/id", "note": "kept" });
    assert_eq!(resolve(&plain, &outputs).unwrap(), plain);
    let scalars = json!([1, "two", null, true, 2.5]);
    assert_eq!(resolve(&scalars, &[]).unwrap(), scalars);
}
