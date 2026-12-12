#![cfg(test)]

use bank::matcher::{MAX_SUGGESTIONS, mentions, name_matches, normalize_name, tokens};
use bank::{MatchRule, OpenItem, Suggestion, TxFacts, auto_matchable, suggest};
use sqlx::types::Uuid;

fn item(id: u128, number: &str, client: &str, outstanding: i64) -> OpenItem {
    OpenItem {
        document_id: Uuid::from_u128(id),
        number: number.into(),
        client_name: client.into(),
        outstanding,
        credit_numbers: Vec::new(),
    }
}

fn credited(outstanding: i64, credits: &[&str]) -> OpenItem {
    OpenItem {
        credit_numbers: credits.iter().map(|n| n.to_string()).collect(),
        ..item(1, "F-2026-0001", "Fictional Bakery BV", outstanding)
    }
}

fn via(found: &[Suggestion]) -> Vec<(String, MatchRule, Option<String>)> {
    let each = found.iter();
    each.map(|s| (s.number.clone(), s.rule, s.credit_note_number.clone()))
        .collect()
}

fn refund(rule: MatchRule, credit: &str) -> (String, MatchRule, Option<String>) {
    ("F-2026-0001".to_string(), rule, Some(credit.to_string()))
}

fn tx<'a>(amount: i64, remittance: Option<&'a str>, name: Option<&'a str>) -> TxFacts<'a> {
    TxFacts {
        amount,
        remittance,
        structured_ref: None,
        counterparty_name: name,
    }
}

fn rules(found: &[Suggestion]) -> Vec<(String, MatchRule)> {
    found.iter().map(|s| (s.number.clone(), s.rule)).collect()
}

fn pair(number: &str, rule: MatchRule) -> (String, MatchRule) {
    (number.to_string(), rule)
}

#[test]
fn exact_needs_the_number_and_the_outstanding_amount() {
    let open = [
        item(1, "F-2026-0001", "Fictional Bakery BV", 12100),
        item(2, "F-2026-0002", "Fictional Studio", 5000),
    ];
    let found = suggest(&tx(12100, Some("Invoice F-2026-0001"), None), &open);
    let expected = Suggestion {
        document_id: Uuid::from_u128(1),
        number: "F-2026-0001".into(),
        client_name: "Fictional Bakery BV".into(),
        outstanding: "121.00".into(),
        rule: MatchRule::Exact,
        credit_note_number: None,
    };
    assert_eq!(found, [expected]);
    assert!(auto_matchable(&found));
    let structured = TxFacts {
        structured_ref: Some("f20260002"),
        ..tx(5000, None, None)
    };
    let found = suggest(&structured, &open);
    assert_eq!(rules(&found), [pair("F-2026-0002", MatchRule::Exact)]);
}

#[test]
fn reference_needs_the_same_sign_and_no_more_than_outstanding() {
    let open = [item(1, "F-2026-0001", "Fictional Bakery BV", 12100)];
    let partial = suggest(&tx(2100, Some("F-2026-0001 part"), None), &open);
    assert_eq!(rules(&partial), [pair("F-2026-0001", MatchRule::Reference)]);
    assert!(!auto_matchable(&partial));
    let more = suggest(&tx(12101, Some("F-2026-0001"), None), &open);
    assert_eq!(more, []);
    let negative = suggest(&tx(-100, Some("F-2026-0001"), None), &open);
    assert_eq!(negative, []);
    let credit = [item(3, "C-0001", "Fictional Studio", -12100)];
    let refund = suggest(&tx(-12100, Some("C-0001"), None), &credit);
    assert_eq!(rules(&refund), [pair("C-0001", MatchRule::Exact)]);
    let part = suggest(&tx(-100, Some("C-0001"), None), &credit);
    assert_eq!(rules(&part), [pair("C-0001", MatchRule::Reference)]);
    let whole = suggest(&tx(-12100, Some("c 0001"), None), &credit);
    assert_eq!(rules(&whole), [pair("C-0001", MatchRule::Exact)]);
}

#[test]
fn amount_and_name_needs_the_client_name_inside_the_counterparty() {
    let open = [
        item(1, "F-1", "Fictional Bakery B.V.", 5000),
        item(2, "F-2", "Fictional Studio", 5000),
    ];
    let named = Some("FICTIONAL   bakery bv holding");
    let found = suggest(&tx(5000, Some("thanks"), named), &open);
    assert_eq!(rules(&found), [pair("F-1", MatchRule::AmountAndName)]);
    assert!(!auto_matchable(&found));
    let other = suggest(&tx(5001, None, named), &open);
    assert_eq!(other, []);
    let unnamed = suggest(&tx(5000, None, None), &open);
    assert_eq!(unnamed, []);
}

#[test]
fn amount_only_needs_exactly_one_open_item_with_that_amount() {
    let open = [
        item(1, "F-1", "Fictional Bakery BV", 5000),
        item(2, "F-2", "Fictional Studio", 7000),
        item(3, "F-3", "Fictional Studio", 7000),
        item(4, "F-4", "Fictional Zero", 0),
    ];
    let found = suggest(&tx(5000, None, Some("Someone Else")), &open);
    assert_eq!(rules(&found), [pair("F-1", MatchRule::AmountOnly)]);
    assert_eq!(found[0].outstanding, "50.00");
    assert_eq!(suggest(&tx(7000, None, None), &open), []);
    assert_eq!(suggest(&tx(0, None, None), &open), []);
    let numbered = suggest(&tx(5000, Some("F-4"), None), &open);
    assert_eq!(rules(&numbered), [pair("F-1", MatchRule::AmountOnly)]);
}

#[test]
fn suggestions_sort_by_rule_then_number_and_stop_at_five() {
    let open = [
        item(9, "F-9", "Fictional Studio", 900),
        item(1, "F-1", "Fictional Bakery BV", 1000),
        item(5, "F-5", "Fictional Bakery BV", 900),
        item(3, "F-3", "Fictional Bakery BV", 1000),
        item(4, "F-4", "Fictional Bakery BV", 1000),
        item(6, "F-6", "Fictional Bakery BV", 1000),
        item(7, "F-7", "Fictional Bakery BV", 1000),
    ];
    let text = "F-9 F-5 F-1 F-3 F-4 F-6 F-7";
    let found = suggest(&tx(900, Some(text), Some("fictional studio")), &open);
    assert_eq!(found.len(), MAX_SUGGESTIONS);
    assert_eq!(
        rules(&found),
        [
            pair("F-5", MatchRule::Exact),
            pair("F-9", MatchRule::Exact),
            pair("F-1", MatchRule::Reference),
            pair("F-3", MatchRule::Reference),
            pair("F-4", MatchRule::Reference),
        ]
    );
    assert!(!auto_matchable(&found));
    let twins = [item(2, "F-1", "A", 100), item(1, "F-1", "B", 100)];
    let found = suggest(&tx(100, Some("F-1"), None), &twins);
    let ids: Vec<Uuid> = found.iter().map(|s| s.document_id).collect();
    assert_eq!(ids, [Uuid::from_u128(1), Uuid::from_u128(2)]);
    assert!(MatchRule::Exact < MatchRule::Reference);
    assert!(MatchRule::Reference < MatchRule::AmountAndName);
    assert!(MatchRule::AmountAndName < MatchRule::AmountOnly);
}

#[test]
fn e2_numbers_match_only_as_whole_tokens() {
    let open = [item(1, "F-2026-0001", "Fictional Bakery BV", 12100)];
    let spaced = suggest(&tx(12100, Some("factuur f 2026 0001 dank"), None), &open);
    assert_eq!(rules(&spaced), [pair("F-2026-0001", MatchRule::Exact)]);
    let longer = suggest(&tx(12100, Some("F-2026-00012"), None), &open);
    assert_eq!(rules(&longer), [pair("F-2026-0001", MatchRule::AmountOnly)]);
    let haystack = tokens("Factuur: F/2026.0001, dank");
    assert_eq!(haystack, ["factuur", "f", "2026", "0001", "dank"]);
    assert!(mentions(&haystack, "F-2026-0001"));
    assert!(mentions(&tokens("xF20260001"), "xF-2026-0001"));
    assert!(!mentions(&tokens("F-2026-00012"), "F-2026-0001"));
    assert!(!mentions(&tokens("AF-2026-0001"), "F-2026-0001"));
    assert!(!mentions(&tokens("F-2026-0001"), "--"));
    assert!(!mentions(&[], "F-1"));
    let two = [
        item(1, "F-2026-0001", "Fictional Bakery BV", 12100),
        item(2, "F-2026-0002", "Fictional Bakery BV", 12100),
    ];
    let both = suggest(&tx(12100, Some("F-2026-0001 F-2026-0002"), None), &two);
    let expected = [
        pair("F-2026-0001", MatchRule::Exact),
        pair("F-2026-0002", MatchRule::Exact),
    ];
    assert_eq!(rules(&both), expected);
    assert!(!auto_matchable(&both));
    let partial = suggest(&tx(100, Some("F-2026-0001 F-2026-0002"), None), &two);
    assert_eq!(partial.len(), 2);
    assert!(partial.iter().all(|s| s.rule == MatchRule::Reference));
    assert!(!auto_matchable(&partial));
}

#[test]
fn e1_a_full_refund_matches_on_the_credit_note_number() {
    let open = [credited(-12100, &["C-2026-0001"])];
    let found = suggest(
        &tx(-12100, Some("Refund credit note C-2026-0001"), None),
        &open,
    );
    let expected = Suggestion {
        document_id: Uuid::from_u128(1),
        number: "F-2026-0001".into(),
        client_name: "Fictional Bakery BV".into(),
        outstanding: "-121.00".into(),
        rule: MatchRule::Exact,
        credit_note_number: Some("C-2026-0001".into()),
    };
    assert_eq!(found, [expected]);
    assert!(auto_matchable(&found));
    let spaced = suggest(&tx(-12100, Some("c 2026 0001"), None), &open);
    assert_eq!(via(&spaced), [refund(MatchRule::Exact, "C-2026-0001")]);
    let longer = suggest(&tx(-12100, Some("C-2026-00011"), None), &open);
    let amount = [("F-2026-0001".to_string(), MatchRule::AmountOnly, None)];
    assert_eq!(via(&longer), amount);
    let named = Some("Fictional Bakery");
    let by_name = suggest(&tx(-12100, Some("C-2026-00011"), named), &open);
    let name = [("F-2026-0001".to_string(), MatchRule::AmountAndName, None)];
    assert_eq!(via(&by_name), name);
}

#[test]
fn e2_a_partial_refund_is_a_reference_and_the_sign_must_agree() {
    let open = [credited(-12100, &["C-2026-0001"])];
    let partial = suggest(&tx(-5000, Some("C-2026-0001"), None), &open);
    assert_eq!(via(&partial), [refund(MatchRule::Reference, "C-2026-0001")]);
    assert!(!auto_matchable(&partial));
    let whole = suggest(&tx(-12100, Some("C-2026-0001 part"), None), &open);
    assert_eq!(via(&whole), [refund(MatchRule::Exact, "C-2026-0001")]);
    let more = suggest(&tx(-12101, Some("C-2026-0001"), None), &open);
    assert_eq!(more, []);
    let wrong_sign = suggest(&tx(12100, Some("C-2026-0001"), None), &open);
    assert_eq!(wrong_sign, []);
    let unpaid = [credited(6050, &["C-2026-0002"])];
    let debit = suggest(&tx(-6050, Some("C-2026-0002"), None), &unpaid);
    assert_eq!(debit, []);
    let small = suggest(&tx(-100, Some("C-2026-0002"), None), &unpaid);
    assert_eq!(small, []);
    let paying = suggest(&tx(100, Some("C-2026-0002"), None), &unpaid);
    assert_eq!(via(&paying), [refund(MatchRule::Reference, "C-2026-0002")]);
}

#[test]
fn e3_the_own_number_wins_and_the_first_credit_note_is_named() {
    let open = [credited(-12100, &["C-2026-0001", "C-2026-0002"])];
    let own = suggest(&tx(-12100, Some("F-2026-0001 C-2026-0002"), None), &open);
    let plain = [("F-2026-0001".to_string(), MatchRule::Exact, None)];
    assert_eq!(via(&own), plain);
    let both = suggest(&tx(-12100, Some("C-2026-0002 C-2026-0001"), None), &open);
    assert_eq!(via(&both), [refund(MatchRule::Exact, "C-2026-0001")]);
    let second = suggest(&tx(-12100, Some("C-2026-0002"), None), &open);
    assert_eq!(via(&second), [refund(MatchRule::Exact, "C-2026-0002")]);
    let neither = suggest(&tx(-5000, Some("C-2026-0003"), None), &open);
    assert_eq!(neither, []);
}

#[test]
fn names_drop_legal_forms_and_collapse_whitespace() {
    assert_eq!(
        normalize_name("  Fictional   B.V.  Bakery VOF "),
        "fictional bakery"
    );
    assert_eq!(normalize_name("Holding NV n.v. v.o.f. bv"), "");
    assert!(name_matches(
        Some("Fictional Bakery"),
        "fictional bakery bv"
    ));
    assert!(name_matches(
        Some("Mr Fictional Bakery Two"),
        "Fictional Bakery"
    ));
    assert!(!name_matches(Some("Fictional"), "Fictional Bakery"));
    assert!(!name_matches(Some("Anyone"), "B.V."));
    assert!(!name_matches(None, "Fictional"));
}
