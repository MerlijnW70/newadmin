#![cfg(test)]

use proposals::policy::{AUTONOMOUS, NOTIFY, PROPOSE, amount_within, spec_of};
use proposals::{AutonomyPolicy, Decision, Level, ProposalStepInput, ToolPolicy, evaluate};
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
