#![cfg(test)]

use kernel::money::{
    Currency, Discount, DocumentInput, LineAmount, Money, MoneyError, Quantity, Totals, UnitPrice,
    VatCategory, VatRate, compute_totals, line_net, round_to_cents,
};
use proptest::prelude::*;
use rust_decimal::Decimal;

const EUR: Currency = Currency::Eur;
const MAX_NET: i64 = 1_000_000_000;

fn rate() -> impl Strategy<Value = VatRate> {
    prop_oneof![
        Just(VatRate::nl_standard()),
        Just(VatRate::nl_reduced()),
        Just(VatRate::zero()),
        (1u32..=10_000).prop_map(|bp| VatRate::new(VatCategory::Standard, bp).unwrap()),
    ]
}

fn lines_with(cents: impl Strategy<Value = i64>) -> impl Strategy<Value = Vec<LineAmount>> {
    prop::collection::vec(
        (cents, rate()).prop_map(|(cents, vat)| LineAmount {
            net: Money::from_cents(cents, EUR),
            vat,
        }),
        0..12,
    )
}

fn discount() -> impl Strategy<Value = Option<Discount>> {
    prop::option::of((0u32..=10_000).prop_map(|basis_points| Discount::Percent { basis_points }))
}

fn input() -> impl Strategy<Value = DocumentInput> {
    (lines_with(-MAX_NET..=MAX_NET), discount()).prop_map(|(lines, discount)| DocumentInput {
        currency: EUR,
        lines,
        discount,
    })
}

fn neg(money: Money) -> Money {
    money.checked_neg().unwrap()
}

fn sum(totals: &Totals, pick: fn(&kernel::money::VatGroup) -> Money) -> Money {
    Money::sum(totals.breakdown.iter().map(pick), EUR).unwrap()
}

fn cents(value: i64) -> Decimal {
    Decimal::from(value)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn p1_totals_are_consistent(input in input()) {
        let totals = compute_totals(&input).unwrap();
        prop_assert_eq!(totals.payable, totals.tax_exclusive.checked_add(totals.vat_total).unwrap());
        prop_assert_eq!(
            totals.tax_exclusive,
            totals.lines_net.checked_sub(totals.allowance_total).unwrap()
        );
    }

    #[test]
    fn p2_breakdown_sums_match_document(input in input()) {
        let totals = compute_totals(&input).unwrap();
        prop_assert_eq!(sum(&totals, |group| group.lines_net), totals.lines_net);
        prop_assert_eq!(sum(&totals, |group| group.allowance), totals.allowance_total);
        prop_assert_eq!(sum(&totals, |group| group.tax), totals.vat_total);
        let line_sum = Money::sum(input.lines.iter().map(|line| line.net), EUR).unwrap();
        prop_assert_eq!(line_sum, totals.lines_net);
    }

    #[test]
    fn p3_line_order_does_not_matter(
        (input, shuffled) in input().prop_flat_map(|input| {
            let lines = Just(input.lines.clone()).prop_shuffle();
            (Just(input), lines)
        })
    ) {
        let reordered = DocumentInput { lines: shuffled, ..input.clone() };
        prop_assert_eq!(compute_totals(&input).unwrap(), compute_totals(&reordered).unwrap());
    }

    #[test]
    fn p4_negating_lines_negates_totals(input in input()) {
        let negated = DocumentInput {
            lines: input
                .lines
                .iter()
                .map(|line| LineAmount { net: neg(line.net), vat: line.vat })
                .collect(),
            ..input.clone()
        };
        let totals = compute_totals(&input).unwrap();
        let flipped = compute_totals(&negated).unwrap();
        prop_assert_eq!(flipped.lines_net, neg(totals.lines_net));
        prop_assert_eq!(flipped.allowance_total, neg(totals.allowance_total));
        prop_assert_eq!(flipped.tax_exclusive, neg(totals.tax_exclusive));
        prop_assert_eq!(flipped.vat_total, neg(totals.vat_total));
        prop_assert_eq!(flipped.payable, neg(totals.payable));
        prop_assert_eq!(flipped.breakdown.len(), totals.breakdown.len());
        for (group, other) in totals.breakdown.iter().zip(&flipped.breakdown) {
            prop_assert_eq!(other.rate, group.rate);
            prop_assert_eq!(other.lines_net, neg(group.lines_net));
            prop_assert_eq!(other.allowance, neg(group.allowance));
            prop_assert_eq!(other.taxable, neg(group.taxable));
            prop_assert_eq!(other.tax, neg(group.tax));
        }
    }

    #[test]
    fn p5_group_tax_is_within_half_a_cent(input in input()) {
        let totals = compute_totals(&input).unwrap();
        let half = Decimal::new(5, 1);
        for group in &totals.breakdown {
            let exact = cents(group.taxable.cents()) * Decimal::from(group.rate.basis_points())
                / Decimal::from(10_000);
            prop_assert!((cents(group.tax.cents()) - exact).abs() <= half);
        }
    }

    #[test]
    fn p6_line_net_is_within_half_a_cent(
        qty in (-1_000_000_000i64..=1_000_000_000, 0u32..=4),
        price in (-1_000_000_000i64..=1_000_000_000, 2u32..=4),
    ) {
        let qty = Quantity::from_decimal(Decimal::new(qty.0, qty.1)).unwrap();
        let price = UnitPrice::from_decimal(Decimal::new(price.0, price.1), EUR).unwrap();
        let exact = qty.value() * price.amount() * Decimal::ONE_HUNDRED;
        let net = line_net(qty, price).unwrap();
        prop_assert!((cents(net.cents()) - exact).abs() <= Decimal::new(5, 1));
        prop_assert_eq!(net.currency(), EUR);
    }

    #[test]
    fn p6_round_to_cents_is_idempotent_on_whole_cents(value in any::<i64>()) {
        prop_assert_eq!(round_to_cents(Decimal::new(value, 2)), Ok(value));
    }

    #[test]
    fn p7_compute_totals_never_panics(
        lines in lines_with(any::<i64>()),
        discount in discount(),
    ) {
        let input = DocumentInput { currency: EUR, lines, discount };
        match compute_totals(&input) {
            Ok(totals) => prop_assert_eq!(
                totals.payable,
                totals.tax_exclusive.checked_add(totals.vat_total).unwrap()
            ),
            Err(error) => prop_assert_eq!(error, MoneyError::Overflow),
        }
    }
}
