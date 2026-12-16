use super::*;
use crate::model::TierRow;
use crate::tiers::TierMode;
use crate::unit::Unit;
use kernel::money::Currency;
use rust_decimal::Decimal;
use std::str::FromStr;

fn dec(text: &str) -> Decimal {
    Decimal::from_str(text).unwrap()
}

fn line(id: u128, quantity: &str, price: &str, optional: bool) -> LineRow {
    LineRow {
        id: Uuid::from_u128(id),
        document_id: Uuid::from_u128(99),
        position: i32::try_from(id).unwrap(),
        description: format!("Line {id}"),
        quantity: dec(quantity),
        unit: Unit::Piece,
        unit_price: dec(price),
        vat_category: "S".into(),
        vat_basis_points: 2100,
        kind: "item".into(),
        optional,
        details: None,
        period_start: None,
        period_end: None,
        period_label: None,
        tier_mode: TierMode::Unit,
        tiers: Vec::new(),
    }
}

fn choice(id: u128, quantity: &str, price: Option<&str>) -> LineChoice {
    LineChoice {
        line_id: Uuid::from_u128(id),
        quantity: Quantity::parse(quantity).unwrap(),
        price: price.map(|price| UnitPrice::parse(price, Currency::Eur).unwrap()),
    }
}

fn shown(lines: &[LineRow]) -> Vec<(u128, Decimal, Decimal, bool)> {
    lines
        .iter()
        .map(|line| {
            (
                line.id.as_u128(),
                line.quantity,
                line.unit_price,
                line.optional,
            )
        })
        .collect()
}

fn lines() -> Vec<LineRow> {
    let mut package = line(4, "500", "95", false);
    package.tier_mode = TierMode::Package;
    package.tiers = vec![
        TierRow {
            line_id: Uuid::from_u128(4),
            from_quantity: dec("500"),
            unit_price: dec("95"),
        },
        TierRow {
            line_id: Uuid::from_u128(4),
            from_quantity: dec("1000"),
            unit_price: dec("135"),
        },
    ];
    vec![
        line(1, "2", "10", false),
        line(2, "1", "50", true),
        line(3, "1", "30", true),
        package,
    ]
}

#[test]
fn only_required_and_included_lines_are_selected() {
    let picked = selected(lines(), &[], &[]);
    let expected = vec![
        (1, dec("2"), dec("10"), false),
        (4, dec("500"), dec("95"), false),
    ];
    assert_eq!(shown(&picked), expected);
    let picked = selected(lines(), &[Uuid::from_u128(3), Uuid::from_u128(9)], &[]);
    let expected = vec![
        (1, dec("2"), dec("10"), false),
        (3, dec("1"), dec("30"), false),
        (4, dec("500"), dec("95"), false),
    ];
    assert_eq!(shown(&picked), expected);
}

#[test]
fn choices_set_the_quantity_and_any_package_price() {
    let chosen = [choice(1, "5", None), choice(4, "1000", Some("135"))];
    let picked = selected(lines(), &[Uuid::from_u128(2)], &chosen);
    let expected = vec![
        (1, dec("5"), dec("10"), false),
        (2, dec("1"), dec("50"), false),
        (4, dec("1000"), dec("135"), false),
    ];
    assert_eq!(shown(&picked), expected);
    let totals = computed(None, &picked).unwrap();
    assert_eq!(totals.totals.tax_exclusive, "235.00");
    assert_eq!(totals.totals.payable, "284.35");
    assert_eq!(totals.optional_net, "0.00");
}

#[test]
fn a_choice_for_a_left_out_line_changes_nothing() {
    let picked = selected(lines(), &[], &[choice(2, "3", Some("1"))]);
    assert_eq!(shown(&picked), shown(&selected(lines(), &[], &[])));
}
