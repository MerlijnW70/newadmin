#![cfg(test)]

use inbox::checks::{
    CURRENCY, IBAN, LINE_SUM, PAYABLE, TAX_SUM, currency_valid, iban_valid, line_sum,
};
use inbox::{DocumentFields, ReadDocument, ReadLine, check, read_document};

fn fixture() -> ReadDocument {
    read_document(include_str!("fixtures/supplier-invoice.xml")).unwrap()
}

fn line(cents: i64) -> ReadLine {
    ReadLine {
        description: "Fictional item".into(),
        quantity: "1".into(),
        line_extension_cents: cents,
    }
}

#[test]
fn r4_codes_are_fixed() {
    assert_eq!(
        [LINE_SUM, TAX_SUM, PAYABLE, IBAN, CURRENCY],
        [
            "inbox_check_line_sum",
            "inbox_check_tax_sum",
            "inbox_check_payable",
            "inbox_check_iban",
            "inbox_check_currency"
        ]
    );
}

#[test]
fn r4_the_fixtures_pass_every_check() {
    assert_eq!(check(&fixture()), Vec::<&str>::new());
    let credit = include_str!("fixtures/supplier-credit-note.xml");
    assert_eq!(check(&read_document(credit).unwrap()), Vec::<&str>::new());
}

#[test]
fn r4_the_lines_must_sum_to_the_line_total() {
    let mut document = fixture();
    assert_eq!(line_sum(&DocumentFields::from(&document)), Some(25050));
    document.line_extension_cents = 25051;
    assert_eq!(check(&document), [LINE_SUM]);
    document.line_extension_cents = 25049;
    assert_eq!(check(&document), [LINE_SUM]);
    document.lines = vec![line(i64::MAX), line(1)];
    assert_eq!(line_sum(&DocumentFields::from(&document)), None);
    assert_eq!(check(&document), [LINE_SUM]);
    document.lines = vec![line(30000), line(-4950)];
    document.line_extension_cents = 25050;
    assert_eq!(check(&document), Vec::<&str>::new());
}

#[test]
fn r4_tax_exclusive_plus_tax_must_be_tax_inclusive() {
    let mut document = fixture();
    document.tax_cents += 1;
    assert_eq!(check(&document), [TAX_SUM]);
    document.payable_cents += 1;
    assert_eq!(check(&document), [TAX_SUM, PAYABLE]);
    let mut document = fixture();
    document.tax_cents -= 1;
    assert_eq!(check(&document), [TAX_SUM]);
    document.tax_exclusive_cents = i64::MAX;
    assert_eq!(check(&document), [TAX_SUM]);
}

#[test]
fn r4_payable_may_not_exceed_tax_inclusive() {
    let mut document = fixture();
    document.payable_cents = document.tax_inclusive_cents + 1;
    assert_eq!(check(&document), [PAYABLE]);
    document.payable_cents = document.tax_inclusive_cents - 1000;
    assert_eq!(check(&document), Vec::<&str>::new());
}

#[test]
fn r4_a_present_payee_iban_must_pass_mod_97() {
    let mut document = fixture();
    document.payee_iban = Some("BE68539007547035".into());
    assert_eq!(check(&document), [IBAN]);
    document.payee_iban = None;
    assert_eq!(check(&document), Vec::<&str>::new());
    for valid in [
        "BE68539007547034",
        "DE89370400440532013000",
        "FR1420041010050500013M02606",
    ] {
        assert!(iban_valid(valid), "{valid}");
    }
    let invalid = [
        "DE89370400440532013001",
        "FR1420041010050500013M02607",
        "be68539007547034",
        "BE6853900754703",
        "B168539007547034",
        "BEX8539007547034",
        "BE68 5390 0754 7034",
        "BE68539007547034BE68539007547034123",
        "",
    ];
    for text in invalid {
        assert!(!iban_valid(text), "{text}");
    }
}

#[test]
fn r4_the_currency_is_three_upper_case_letters() {
    let mut document = fixture();
    document.currency = "eur".into();
    assert_eq!(check(&document), [CURRENCY]);
    for valid in ["EUR", "USD", "GBP"] {
        assert!(currency_valid(valid), "{valid}");
    }
    for invalid in ["EU", "EURO", "Eur", "E1R", "", "€UR"] {
        assert!(!currency_valid(invalid), "{invalid}");
    }
}

#[test]
fn r4_every_failure_is_listed_in_order() {
    let mut document = fixture();
    document.line_extension_cents = 1;
    document.tax_cents = 0;
    document.payable_cents = i64::MAX;
    document.payee_iban = Some("DE00370400440532013000".into());
    document.currency = "XX".into();
    assert_eq!(
        check(&document),
        [LINE_SUM, TAX_SUM, PAYABLE, IBAN, CURRENCY]
    );
}

fn manual() -> DocumentFields {
    let line = |description: &str, quantity: &str, cents| ReadLine {
        description: description.into(),
        quantity: quantity.into(),
        line_extension_cents: cents,
    };
    DocumentFields {
        kind: "invoice".into(),
        number: "SUP-2026-0101".into(),
        issue_date: "2026-03-02".into(),
        due_date: Some("2026-04-01".into()),
        currency: "EUR".into(),
        supplier_name: "Fictional Supplier BV".into(),
        supplier_vat: Some("BE0123456749".into()),
        supplier_coc: Some("0123456749".into()),
        payee_iban: Some("BE68539007547034".into()),
        lines: vec![
            line("Fictional consulting", "2", 20000),
            line("Fictional licence & support", "1.5", 5050),
        ],
        line_extension_cents: 25050,
        tax_exclusive_cents: 25050,
        tax_cents: 5261,
        tax_inclusive_cents: 30311,
        payable_cents: 30311,
    }
}

type Pair = fn(&mut ReadDocument, &mut DocumentFields);

const SAME_VALUES: [(Pair, &[&str]); 7] = [
    (|_, _| {}, &[]),
    (
        |d, f| (d.line_extension_cents, f.line_extension_cents) = (25051, 25051),
        &[LINE_SUM.as_str()],
    ),
    (
        |d, f| (d.tax_cents, f.tax_cents) = (5262, 5262),
        &[TAX_SUM.as_str()],
    ),
    (
        |d, f| (d.payable_cents, f.payable_cents) = (30312, 30312),
        &[PAYABLE.as_str()],
    ),
    (
        |d, f| {
            let iban = Some("BE68539007547035".to_string());
            (d.payee_iban, f.payee_iban) = (iban.clone(), iban);
        },
        &[IBAN.as_str()],
    ),
    (
        |d, f| (d.currency, f.currency) = ("eur".into(), "eur".into()),
        &[CURRENCY.as_str()],
    ),
    (
        |d, f| {
            d.lines[0].line_extension_cents = 1;
            f.lines[0].line_extension_cents = 1;
            (d.tax_exclusive_cents, f.tax_exclusive_cents) = (0, 0);
        },
        &[LINE_SUM.as_str(), TAX_SUM.as_str()],
    ),
];

#[test]
fn r2_r5_ubl_and_manual_give_identical_failures_for_the_same_values() {
    assert_eq!(DocumentFields::from(&fixture()), manual());
    for (index, (change, expected)) in SAME_VALUES.into_iter().enumerate() {
        let (mut document, mut fields) = (fixture(), manual());
        change(&mut document, &mut fields);
        assert_eq!(DocumentFields::from(&document), fields, "case {index}");
        assert_eq!(check(&document), expected, "case {index}");
        assert_eq!(check(&fields), expected, "case {index}");
        assert_eq!(check(fields), expected, "case {index}");
    }
}

#[test]
fn e1_a_credit_note_keeps_positive_amounts_and_the_kind_carries_the_sign() {
    let credit = include_str!("fixtures/supplier-credit-note.xml");
    let fields = DocumentFields::from(&read_document(credit).unwrap());
    assert_eq!(fields.kind, "credit_note");
    let amounts = [
        fields.line_extension_cents,
        fields.tax_exclusive_cents,
        fields.tax_cents,
        fields.tax_inclusive_cents,
        fields.payable_cents,
    ];
    assert_eq!(amounts, [25050, 25050, 5261, 30311, 30311]);
    assert_eq!(check(&fields), Vec::<&str>::new());
    let manual = DocumentFields {
        kind: "credit_note".into(),
        ..manual()
    };
    assert_eq!(check(&manual), Vec::<&str>::new());
}
