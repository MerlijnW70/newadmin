#![cfg(test)]

use proposals::policy::{
    AUTONOMOUS, CLIENT_EDITS, NOTIFY, PROPOSE, RECIPIENT_FIELDS, amount_within, cents_of,
    changes_recipient, recipient_fields, spec_of, total_cents,
};
use proposals::{
    AutonomyPolicy, Decision, Facts, Level, ProposalStepInput, ToolPolicy, evaluate, evaluate_with,
};
use serde_json::{Value, json};

const NOT_ALLOWED: [&str; 6] = [
    "documents.issue",
    "documents.credit_invoice",
    "documents.send_quote",
    "documents.accept_quote",
    "documents.decline_quote",
    "payments.void",
];

fn policy(rules: &[(&str, Level, Option<i64>)]) -> AutonomyPolicy {
    AutonomyPolicy {
        version: 4,
        deadline_days: 3,
        tools: rules
            .iter()
            .map(|(tool, level, max_cents)| ToolPolicy {
                tool: tool.to_string(),
                level: *level,
                max_cents: *max_cents,
                max_cents_per_day: None,
            })
            .collect(),
    }
}

fn step(tool: &str, input: Value) -> ProposalStepInput {
    ProposalStepInput {
        tool: tool.into(),
        input,
    }
}

fn client() -> ProposalStepInput {
    step(
        "clients.create",
        json!({ "input": { "kind": "company", "name": "Fictional Bakery BV" } }),
    )
}

fn document() -> ProposalStepInput {
    step("documents.create", json!({ "kind": "invoice" }))
}

fn payment(amount: Value) -> ProposalStepInput {
    let document = json!({ "$step": 0, "$pointer": "/id" });
    step(
        "payments.record",
        json!({ "document_id": document, "amount": amount, "method": "cash" }),
    )
}

fn limited(max_cents: Option<i64>) -> AutonomyPolicy {
    policy(&[("payments.record", Level::Autonomous, max_cents)])
}

#[test]
fn levels_parse_and_print_and_the_default_policy_proposes() {
    let levels = [
        (PROPOSE, Level::Propose),
        (NOTIFY, Level::Notify),
        (AUTONOMOUS, Level::Autonomous),
    ];
    for (text, level) in levels {
        assert_eq!(Level::parse(text), Some(level));
        assert_eq!(level.as_str(), text);
    }
    assert_eq!(
        [PROPOSE, NOTIFY, AUTONOMOUS],
        ["propose", "notify", "autonomous"]
    );
    for text in ["", "Autonomous", "auto", "review"] {
        assert_eq!(Level::parse(text), None, "{text}");
    }
    let default = AutonomyPolicy::default();
    assert_eq!(
        (default.version, default.deadline_days, default.tools.len()),
        (0, 3, 0)
    );
    assert_eq!(evaluate(&default, &[client()]), Decision::Review);
    assert_eq!(
        spec_of("clients.create").map(|s| s.name),
        Some("clients.create")
    );
    assert_eq!(spec_of("members.invite"), None);
}

#[test]
fn no_steps_unknown_read_and_propose_tools_go_to_review() {
    let all = policy(&[
        ("clients.create", Level::Autonomous, None),
        ("documents.create", Level::Propose, None),
        ("clients.list", Level::Autonomous, None),
        ("members.invite", Level::Autonomous, None),
    ]);
    assert_eq!(evaluate(&all, &[]), Decision::Review);
    assert_eq!(evaluate(&all, &[client()]), Decision::Autonomous);
    assert_eq!(evaluate(&all, &[client(), document()]), Decision::Review);
    assert_eq!(evaluate(&all, &[document(), client()]), Decision::Review);
    let read = step("clients.list", json!({}));
    assert_eq!(evaluate(&all, &[client(), read]), Decision::Review);
    let unknown = step("members.invite", json!({}));
    assert_eq!(evaluate(&all, &[unknown, client()]), Decision::Review);
    let missing = step("clients.update", json!({}));
    assert_eq!(evaluate(&all, &[client(), missing]), Decision::Review);
}

#[test]
fn notify_anywhere_makes_the_whole_proposal_notify() {
    let mixed = policy(&[
        ("clients.create", Level::Autonomous, None),
        ("documents.create", Level::Notify, None),
    ]);
    assert_eq!(evaluate(&mixed, &[client()]), Decision::Autonomous);
    assert_eq!(evaluate(&mixed, &[document()]), Decision::AutoNotify);
    assert_eq!(
        evaluate(&mixed, &[client(), document()]),
        Decision::AutoNotify
    );
    assert_eq!(
        evaluate(&mixed, &[document(), client(), client()]),
        Decision::AutoNotify
    );
}

#[test]
fn the_not_allowed_tools_always_go_to_review() {
    for tool in NOT_ALLOWED {
        for level in [Level::Notify, Level::Autonomous] {
            let rules = policy(&[(tool, level, None), ("clients.create", level, None)]);
            let steps = [client(), step(tool, json!({ "id": "x" }))];
            assert_eq!(evaluate(&rules, &steps), Decision::Review, "{tool}");
        }
    }
    let record = policy(&[("payments.record", Level::Notify, None)]);
    let steps = [payment(json!("999999.99"))];
    assert_eq!(evaluate(&record, &steps), Decision::AutoNotify);
}

#[test]
fn the_maximum_amount_allows_equal_and_refuses_a_cent_more() {
    let max = limited(Some(50_000));
    let cases = [
        (json!("500.00"), Decision::Autonomous),
        (json!("500"), Decision::Autonomous),
        (json!("499.99"), Decision::Autonomous),
        (json!("500.01"), Decision::Review),
        (json!("-500.00"), Decision::Autonomous),
        (json!("-500.01"), Decision::Review),
        (json!("-600.00"), Decision::Review),
        (json!("0"), Decision::Review),
        (json!("5.001"), Decision::Review),
        (json!("ten"), Decision::Review),
        (json!(5), Decision::Review),
        (Value::Null, Decision::Review),
        (
            json!({ "$step": 0, "$pointer": "/amount" }),
            Decision::Review,
        ),
    ];
    for (amount, decision) in cases {
        assert_eq!(
            evaluate(&max, &[payment(amount.clone())]),
            decision,
            "{amount}"
        );
    }
    let without = step("payments.record", json!({ "method": "cash" }));
    assert_eq!(evaluate(&max, &[without]), Decision::Autonomous);
    let unlimited = limited(None);
    let large = [payment(json!("-600.00")), payment(json!("ten"))];
    assert_eq!(evaluate(&unlimited, &large), Decision::Autonomous);
}

#[test]
fn amounts_compare_by_absolute_value() {
    let input = |amount: &str| json!({ "amount": amount });
    assert!(amount_within(&input("1.00"), 100));
    assert!(amount_within(&input("-1.00"), 100));
    assert!(!amount_within(&input("1.01"), 100));
    assert!(!amount_within(&input("-1.01"), 100));
    assert!(amount_within(&json!({}), 1));
    assert!(amount_within(&json!("1.00"), 1));
    assert!(!amount_within(&json!({ "amount": 1 }), 100));
    assert!(!amount_within(&json!({ "amount": "" }), 100));
}

fn daily(max: Option<i64>, per_day: Option<i64>) -> AutonomyPolicy {
    let mut rules = limited(max);
    rules.tools[0].max_cents_per_day = per_day;
    rules
}

fn spent(cents: i64) -> Facts {
    Facts {
        spent_cents: [("payments.record".to_string(), cents)].into(),
        ..Facts::default()
    }
}

#[test]
fn r3_the_amounts_of_one_tool_add_up_within_a_proposal() {
    let max = limited(Some(10_000));
    let sixty = || payment(json!("60.00"));
    assert_eq!(evaluate(&max, &[sixty(), sixty()]), Decision::Review);
    assert_eq!(
        evaluate(&max, &[payment(json!("100.00"))]),
        Decision::Autonomous
    );
    let split = [payment(json!("40.00")), payment(json!("-60.00"))];
    assert_eq!(evaluate(&max, &split), Decision::Autonomous);
    let over = [payment(json!("40.00")), payment(json!("-60.01"))];
    assert_eq!(evaluate(&max, &over), Decision::Review);
    let with_client = policy(&[
        ("payments.record", Level::Autonomous, Some(10_000)),
        ("clients.create", Level::Autonomous, Some(1)),
    ]);
    let mixed = [client(), sixty(), client()];
    assert_eq!(evaluate(&with_client, &mixed), Decision::Autonomous);
    assert_eq!(
        total_cents(&[sixty(), client(), sixty()], "payments.record"),
        Some(12_000)
    );
    assert_eq!(total_cents(&[client()], "payments.record"), Some(0));
    assert_eq!(
        total_cents(&[sixty(), payment(json!(5))], "payments.record"),
        None
    );
    let huge = payment(json!("92233720368547758.07"));
    assert_eq!(total_cents(&[huge.clone(), huge], "payments.record"), None);
    assert_eq!(cents_of(&json!({ "amount": "-1.50" })), Some(150));
    assert_eq!(cents_of(&json!({})), Some(0));
    assert_eq!(cents_of(&json!({ "amount": null })), None);
}

#[test]
fn r3_the_daily_limit_counts_what_was_applied_automatically() {
    let fifty = [payment(json!("50.00"))];
    let max = daily(Some(10_000), None);
    assert_eq!(
        evaluate_with(&max, &fifty, &spent(5_000)),
        Decision::Autonomous
    );
    assert_eq!(evaluate_with(&max, &fifty, &spent(5_001)), Decision::Review);
    assert_eq!(
        evaluate_with(&max, &fifty, &spent(10_000)),
        Decision::Review
    );
    let wide = daily(Some(10_000), Some(50_000));
    assert_eq!(
        evaluate_with(&wide, &fifty, &spent(45_000)),
        Decision::Autonomous
    );
    assert_eq!(
        evaluate_with(&wide, &fifty, &spent(45_001)),
        Decision::Review
    );
    let only_day = daily(None, Some(10_000));
    let large = [payment(json!("90.00")), payment(json!("10.00"))];
    assert_eq!(
        evaluate_with(&only_day, &large, &spent(0)),
        Decision::Autonomous
    );
    assert_eq!(
        evaluate_with(&only_day, &large, &spent(1)),
        Decision::Review
    );
    assert_eq!(
        evaluate_with(&only_day, &[payment(json!("ten"))], &spent(0)),
        Decision::Review
    );
    let unlimited = daily(None, None);
    assert_eq!(
        evaluate_with(&unlimited, &fifty, &spent(i64::MAX)),
        Decision::Autonomous
    );
    let other = policy(&[
        ("payments.record", Level::Autonomous, Some(100)),
        ("clients.create", Level::Autonomous, None),
    ]);
    assert_eq!(
        evaluate_with(&other, &[client()], &spent(i64::MAX)),
        Decision::Autonomous
    );
    assert_eq!(
        evaluate_with(&max, &fifty, &spent(i64::MAX)),
        Decision::Review
    );
}

#[test]
fn r2_an_untrusted_proposal_always_goes_to_review() {
    let all = policy(&[("clients.create", Level::Autonomous, None)]);
    let untrusted = Facts {
        untrusted: true,
        ..Facts::default()
    };
    assert_eq!(
        evaluate_with(&all, &[client()], &Facts::default()),
        Decision::Autonomous
    );
    assert_eq!(
        evaluate_with(&all, &[client()], &untrusted),
        Decision::Review
    );
    let notify = policy(&[("clients.create", Level::Notify, None)]);
    assert_eq!(
        evaluate_with(&notify, &[client()], &untrusted),
        Decision::Review
    );
}

fn client_update(email: Value, phone: &str) -> ProposalStepInput {
    let id = "67e55044-10b1-426f-9247-bb680e5fe0c8";
    let input = json!({
        "kind": "company",
        "name": "Fictional Bakery BV",
        "email": email,
        "phone": phone,
        "vat_number": "BE0123456789",
    });
    step(
        "clients.update",
        json!({ "id": id, "expected_version": 1, "input": input }),
    )
}

#[test]
fn r4_recipient_fields_are_pinned_and_compared_with_the_stored_value() {
    let expected: [(&str, &[&str]); 2] = [
        (
            "clients.update",
            &["/input/email", "/input/vat_number", "/input/coc_number"],
        ),
        ("mail.send_document", &["/to", "/cc"]),
    ];
    assert_eq!(RECIPIENT_FIELDS, expected);
    assert_eq!(CLIENT_EDITS, ["clients.update"]);
    assert_eq!(recipient_fields("clients.update"), expected[0].1);
    assert_eq!(recipient_fields("mail.send_document"), ["/to", "/cc"]);
    assert!(recipient_fields("clients.create").is_empty());
    let stored = json!({ "input": {
        "email": "ann@example.com", "phone": "1", "vat_number": "BE0123456789", "coc_number": null,
    } });
    let same = client_update(json!("ann@example.com"), "2");
    assert!(!changes_recipient(&same, &stored));
    assert!(changes_recipient(
        &client_update(json!("eve@example.com"), "1"),
        &stored
    ));
    assert!(changes_recipient(&client_update(Value::Null, "1"), &stored));
    assert!(changes_recipient(&same, &Value::Null));
    let mut coc = same.clone();
    coc.input["input"]["coc_number"] = json!("12345678");
    assert!(changes_recipient(&coc, &stored));
    coc.input["input"]["coc_number"] = json!("");
    assert!(!changes_recipient(&coc, &stored));
    let mail = |to: Value, cc: Value| step("mail.send_document", json!({ "to": to, "cc": cc }));
    assert!(!changes_recipient(
        &mail(json!([]), Value::Null),
        &Value::Null
    ));
    assert!(changes_recipient(
        &mail(json!(["eve@example.com"]), json!([])),
        &Value::Null
    ));
    assert!(changes_recipient(
        &mail(json!([]), json!(["eve@example.com"])),
        &Value::Null
    ));
    assert!(!changes_recipient(&client(), &Value::Null));
}

#[test]
fn r4_a_recipient_change_is_never_autonomous() {
    let rules = policy(&[("clients.update", Level::Autonomous, None)]);
    let stored = json!({ "input": { "email": "ann@example.com", "vat_number": "BE0123456789" } });
    let facts = |current: Value| Facts {
        current: vec![current],
        ..Facts::default()
    };
    let phone = [client_update(json!("ann@example.com"), "2")];
    assert_eq!(
        evaluate_with(&rules, &phone, &facts(stored.clone())),
        Decision::Autonomous
    );
    let email = [client_update(json!("eve@example.com"), "2")];
    assert_eq!(
        evaluate_with(&rules, &email, &facts(stored)),
        Decision::Review
    );
    assert_eq!(evaluate(&rules, &phone), Decision::Review);
}
