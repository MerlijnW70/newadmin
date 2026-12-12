#![cfg(test)]

use std::str::FromStr;

use kernel::money::{
    Currency, Discount, DocumentInput, LineAmount, Money, MoneyError, Quantity, UnitPrice,
    VatCategory, VatGroup, VatRate, compute_totals, line_net, round_to_cents,
};
use kernel::{AppError, codes};
use rust_decimal::Decimal;

const EUR: Currency = Currency::Eur;

fn dec(text: &str) -> Decimal {
    Decimal::from_str(text).unwrap()
}

fn eur(cents: i64) -> Money {
    Money::from_cents(cents, EUR)
}

fn net(qty: &str, price: &str) -> Result<Money, MoneyError> {
    line_net(Quantity::parse(qty)?, UnitPrice::parse(price, EUR)?)
}

fn line(cents: i64, vat: VatRate) -> LineAmount {
    LineAmount {
        net: eur(cents),
        vat,
    }
}

fn document(lines: Vec<LineAmount>, discount: Option<u32>) -> DocumentInput {
    DocumentInput {
        currency: EUR,
        lines,
        discount: discount.map(|basis_points| Discount::Percent { basis_points }),
    }
}

fn s(basis_points: u32) -> VatRate {
    VatRate::new(VatCategory::Standard, basis_points).unwrap()
}

#[test]
fn e1_round_to_cents_rounds_half_away_from_zero() {
    assert_eq!(round_to_cents(dec("0.005")), Ok(1));
    assert_eq!(round_to_cents(dec("-0.005")), Ok(-1));
    assert_eq!(round_to_cents(dec("0.0049")), Ok(0));
    assert_eq!(round_to_cents(dec("-0.0049")), Ok(0));
    assert_eq!(round_to_cents(dec("2.675")), Ok(268));
    assert_eq!(round_to_cents(dec("-2.675")), Ok(-268));
    assert_eq!(round_to_cents(dec("12.34")), Ok(1234));
    assert_eq!(round_to_cents(dec("7")), Ok(700));
}

#[test]
fn e1_round_to_cents_reports_overflow() {
    assert_eq!(round_to_cents(Decimal::MAX), Err(MoneyError::Overflow));
    assert_eq!(
        round_to_cents(dec("100000000000000000")),
        Err(MoneyError::Overflow)
    );
    assert_eq!(round_to_cents(dec("92233720368547758.07")), Ok(i64::MAX));
    assert_eq!(round_to_cents(dec("-92233720368547758.08")), Ok(i64::MIN));
}

#[test]
fn e1_line_net_examples() {
    assert_eq!(net("3", "0.3333"), Ok(eur(100)));
    assert_eq!(net("2500000", "0.0125"), Ok(eur(3_125_000)));
    assert_eq!(net("-2", "10.005"), Ok(eur(-2001)));
    assert_eq!(net("1000000000", "10000000000"), Err(MoneyError::Overflow));
}

fn group(rate: VatRate, cents: [i64; 4]) -> VatGroup {
    VatGroup {
        rate,
        lines_net: eur(cents[0]),
        allowance: eur(cents[1]),
        taxable: eur(cents[2]),
        tax: eur(cents[3]),
    }
}

#[test]
fn e2_worked_document_example() {
    let input = document(
        vec![
            line(1_000, VatRate::zero()),
            line(5_000, VatRate::nl_reduced()),
            line(10_000, VatRate::nl_standard()),
        ],
        Some(500),
    );
    let totals = compute_totals(&input).unwrap();
    assert_eq!(
        totals.breakdown,
        vec![
            group(VatRate::nl_standard(), [10_000, 500, 9_500, 1_995]),
            group(VatRate::nl_reduced(), [5_000, 250, 4_750, 428]),
            group(VatRate::zero(), [1_000, 50, 950, 0]),
        ]
    );
    assert_eq!(totals.lines_net, eur(16_000));
    assert_eq!(totals.allowance_total, eur(800));
    assert_eq!(totals.tax_exclusive, eur(15_200));
    assert_eq!(totals.vat_total, eur(2_423));
    assert_eq!(totals.payable, eur(17_623));
    assert_eq!(totals.payable.to_plain_string(), "176.23");
}

#[test]
fn e2_full_discount_and_no_discount() {
    let lines = vec![line(10_000, VatRate::nl_standard())];
    let full = compute_totals(&document(lines.clone(), Some(10_000))).unwrap();
    assert_eq!(
        full.breakdown,
        vec![group(VatRate::nl_standard(), [10_000, 10_000, 0, 0])]
    );
    assert_eq!(full.payable, eur(0));
    let none = compute_totals(&document(lines, None)).unwrap();
    assert_eq!(
        none.breakdown,
        vec![group(VatRate::nl_standard(), [10_000, 0, 10_000, 2_100])]
    );
    assert_eq!(none.payable, eur(12_100));
}

#[test]
fn e2_empty_document_is_all_zero() {
    let totals = compute_totals(&document(Vec::new(), Some(500))).unwrap();
    assert_eq!(totals.lines_net, eur(0));
    assert_eq!(totals.allowance_total, eur(0));
    assert_eq!(totals.tax_exclusive, eur(0));
    assert_eq!(totals.vat_total, eur(0));
    assert_eq!(totals.payable, eur(0));
    assert!(totals.breakdown.is_empty());
}

#[test]
fn e3_vat_is_computed_per_group() {
    let rate = VatRate::nl_standard();
    let input = document(vec![line(10, rate), line(10, rate), line(10, rate)], None);
    let totals = compute_totals(&input).unwrap();
    assert_eq!(totals.breakdown, vec![group(rate, [30, 0, 30, 6])]);
    assert_eq!(totals.vat_total, eur(6));
    assert_eq!(totals.payable, eur(36));
}

#[test]
fn e4_vat_rate_validation() {
    use VatCategory::*;
    assert_eq!(VatRate::new(Standard, 0), Err(MoneyError::InvalidRate));
    assert_eq!(VatRate::new(Zero, 900), Err(MoneyError::InvalidRate));
    assert_eq!(VatRate::new(Standard, 10_001), Err(MoneyError::InvalidRate));
    assert_eq!(VatRate::new(Standard, 1).unwrap().basis_points(), 1);
    assert_eq!(
        VatRate::new(Standard, 10_000).unwrap().basis_points(),
        10_000
    );
    for category in [
        Zero,
        Exempt,
        ReverseCharge,
        IntraCommunity,
        Export,
        OutsideScope,
    ] {
        let rate = VatRate::new(category, 0).unwrap();
        assert_eq!(rate.category(), category);
        assert_eq!(rate.basis_points(), 0);
        assert_eq!(VatRate::new(category, 1), Err(MoneyError::InvalidRate));
    }
}

#[test]
fn e4_vat_categories_presets_and_order() {
    use VatCategory::*;
    let codes = [
        (Standard, "S"),
        (Zero, "Z"),
        (Exempt, "E"),
        (ReverseCharge, "AE"),
        (IntraCommunity, "K"),
        (Export, "G"),
        (OutsideScope, "O"),
    ];
    for (category, code) in codes {
        assert_eq!(category.code(), code);
    }
    assert_eq!(VatRate::nl_standard(), s(2_100));
    assert_eq!(VatRate::nl_reduced(), s(900));
    assert_eq!(VatRate::zero(), VatRate::new(Zero, 0).unwrap());
    let mut rates = [
        VatRate::zero(),
        s(900),
        VatRate::new(OutsideScope, 0).unwrap(),
        s(2_100),
        VatRate::new(Exempt, 0).unwrap(),
        VatRate::new(IntraCommunity, 0).unwrap(),
        VatRate::new(ReverseCharge, 0).unwrap(),
        VatRate::new(Export, 0).unwrap(),
    ];
    rates.sort();
    let order: Vec<(&str, u32)> = rates
        .iter()
        .map(|rate| (rate.category().code(), rate.basis_points()))
        .collect();
    assert_eq!(
        order,
        vec![
            ("AE", 0),
            ("E", 0),
            ("G", 0),
            ("K", 0),
            ("O", 0),
            ("S", 2_100),
            ("S", 900),
            ("Z", 0),
        ]
    );
    assert_eq!(
        s(900).partial_cmp(&s(2_100)),
        Some(std::cmp::Ordering::Greater)
    );
}

#[test]
fn e4_discount_validation() {
    let lines = vec![line(100, VatRate::zero())];
    assert_eq!(
        compute_totals(&document(lines.clone(), Some(10_001))),
        Err(MoneyError::InvalidDiscount)
    );
    assert_eq!(
        compute_totals(&document(Vec::new(), Some(10_001))),
        Err(MoneyError::InvalidDiscount)
    );
    assert!(compute_totals(&document(lines, Some(10_000))).is_ok());
}

#[test]
fn e4_quantity_parsing_is_strict() {
    for text in [
        "1,5",
        "1e3",
        " 1",
        "1 ",
        "",
        "1.23456",
        "1000000001",
        "-1000000001",
        ".5",
        "-.5",
        "1.",
        "-",
        "+1",
        "--1",
        "1.2.3",
        "1_000",
        "0x10",
        "1000000000.0001",
    ] {
        assert_eq!(
            Quantity::parse(text),
            Err(MoneyError::InvalidQuantity),
            "{text:?}"
        );
    }
    for (text, value) in [
        ("1", "1"),
        ("-2", "-2"),
        ("0.0001", "0.0001"),
        ("1.5", "1.5"),
        ("1000000000", "1000000000"),
        ("-1000000000", "-1000000000"),
        ("1.00000", "1"),
        ("007", "7"),
    ] {
        assert_eq!(
            Quantity::parse(text).unwrap().value(),
            dec(value),
            "{text:?}"
        );
    }
}

#[test]
fn e4_quantity_from_decimal_applies_limits() {
    assert_eq!(
        Quantity::from_decimal(dec("2.5")).unwrap().value(),
        dec("2.5")
    );
    assert!(Quantity::from_decimal(dec("-1000000000")).is_ok());
    for text in ["1000000001", "0.00001", "-1000000000.0001"] {
        assert_eq!(
            Quantity::from_decimal(dec(text)),
            Err(MoneyError::InvalidQuantity)
        );
    }
}

#[test]
fn e4_unit_price_parsing_and_limits() {
    let price = UnitPrice::parse("0.0125", EUR).unwrap();
    assert_eq!(price.amount(), dec("0.0125"));
    assert_eq!(price.currency(), EUR);
    assert!(UnitPrice::parse("10000000000", EUR).is_ok());
    assert!(UnitPrice::parse("-10000000000", EUR).is_ok());
    for text in ["10000000000.0001", "0.00001", "1,25", "1e2", "", "€1", ".5"] {
        assert_eq!(
            UnitPrice::parse(text, EUR),
            Err(MoneyError::InvalidPrice),
            "{text:?}"
        );
    }
    let from = UnitPrice::from_decimal(dec("-3.5"), EUR).unwrap();
    assert_eq!((from.amount(), from.currency()), (dec("-3.5"), EUR));
    for text in ["10000000001", "0.12345"] {
        assert_eq!(
            UnitPrice::from_decimal(dec(text), EUR),
            Err(MoneyError::InvalidPrice)
        );
    }
}

#[test]
fn e5_overflow_is_an_error() {
    assert_eq!(eur(i64::MAX).checked_add(eur(1)), Err(MoneyError::Overflow));
    assert_eq!(eur(i64::MIN).checked_sub(eur(1)), Err(MoneyError::Overflow));
    assert_eq!(eur(i64::MIN).checked_neg(), Err(MoneyError::Overflow));
    assert_eq!(
        Money::sum([eur(i64::MAX), eur(1)], EUR),
        Err(MoneyError::Overflow)
    );
    let rate = VatRate::zero();
    let input = document(vec![line(i64::MAX, rate), line(1, rate)], None);
    assert_eq!(compute_totals(&input), Err(MoneyError::Overflow));
    let split = document(
        vec![line(i64::MAX, rate), line(1, VatRate::nl_standard())],
        None,
    );
    assert_eq!(compute_totals(&split), Err(MoneyError::Overflow));
}

#[test]
fn e5_money_arithmetic() {
    assert_eq!(eur(150).checked_add(eur(-50)), Ok(eur(100)));
    assert_eq!(eur(150).checked_sub(eur(200)), Ok(eur(-50)));
    assert_eq!(eur(150).checked_neg(), Ok(eur(-150)));
    assert_eq!(Money::sum([eur(1), eur(2), eur(3)], EUR), Ok(eur(6)));
    assert_eq!(Money::sum([], EUR), Ok(eur(0)));
    assert_eq!(Money::zero(EUR), eur(0));
    assert_eq!(eur(42).cents(), 42);
    assert_eq!(eur(42).currency(), EUR);
    assert!(eur(-1) < eur(0));
    assert_eq!(EUR.code(), "EUR");
    assert_eq!(EUR.minor_units(), 2);
}

#[test]
fn e5_money_errors_map_to_app_errors() {
    assert_eq!(
        AppError::from(MoneyError::Overflow),
        AppError::Internal("money arithmetic overflow".into())
    );
    for (error, code, message) in [
        (
            MoneyError::CurrencyMismatch,
            codes::CURRENCY_MISMATCH,
            "currency mismatch",
        ),
        (
            MoneyError::InvalidQuantity,
            codes::INVALID_QUANTITY,
            "invalid quantity",
        ),
        (
            MoneyError::InvalidPrice,
            codes::INVALID_PRICE,
            "invalid price",
        ),
        (
            MoneyError::InvalidRate,
            codes::INVALID_RATE,
            "invalid VAT rate",
        ),
        (
            MoneyError::InvalidDiscount,
            codes::INVALID_DISCOUNT,
            "invalid discount",
        ),
    ] {
        assert_eq!(
            AppError::from(error),
            AppError::BadRequest {
                code,
                message: message.into()
            }
        );
    }
}

#[test]
fn e6_plain_string() {
    assert_eq!(eur(-123_405).to_plain_string(), "-1234.05");
    assert_eq!(eur(0).to_plain_string(), "0.00");
    assert_eq!(eur(5).to_plain_string(), "0.05");
    assert_eq!(eur(100_000).to_plain_string(), "1000.00");
}
