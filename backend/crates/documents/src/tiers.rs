use kernel::Code;
use kernel::FieldError;
use kernel::codes::{INVALID_PRICE, INVALID_QUANTITY};
use kernel::money::{Currency, Quantity, UnitPrice};
use rust_decimal::Decimal;
use serde_json::{Value, json};

use crate::codes::{TIERS_NOT_ALLOWED, TIERS_NOT_ASCENDING, TOO_MANY_TIERS};
use crate::extras::LineKind;
use crate::model::{LineTier, TierInput};
use crate::validate::{Errors, Spec};
use crate::view::plain;

pub const MAX_TIERS: usize = 20;

const NOT_ALLOWED: Spec = (
    "line.tiers",
    TIERS_NOT_ALLOWED,
    "Only item lines can have tiers",
);
const TOO_MANY: Spec = ("line.tiers", TOO_MANY_TIERS, "A line has at most 20 tiers");
const NOT_ASCENDING: Spec = (
    "line.tiers",
    TIERS_NOT_ASCENDING,
    "Tier quantities must be strictly ascending",
);

impl Errors {
    fn push(&mut self, field: String, code: Code, message: &str) {
        let message = message.into();
        self.0.push(FieldError {
            field,
            code,
            detail: None,
            message,
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tier {
    pub from_quantity: Quantity,
    pub unit_price: UnitPrice,
}

impl Tier {
    pub fn audit(&self) -> Value {
        json!({
            "from_quantity": plain(self.from_quantity.value()),
            "unit_price": plain(self.unit_price.amount()),
        })
    }

    pub fn view(&self) -> LineTier {
        LineTier {
            from_quantity: plain(self.from_quantity.value()),
            unit_price: plain(self.unit_price.amount()),
        }
    }
}

pub fn effective_unit_price(
    quantity: Quantity,
    unit_price: UnitPrice,
    tiers: &[Tier],
) -> UnitPrice {
    let size = quantity.value().abs();
    tiers
        .iter()
        .filter(|tier| tier.from_quantity.value() <= size)
        .max_by_key(|tier| tier.from_quantity)
        .map_or(unit_price, |tier| tier.unit_price)
}

pub fn next_tier(quantity: Quantity, tiers: &[Tier]) -> Option<Tier> {
    let size = quantity.value().abs();
    tiers
        .iter()
        .filter(|tier| tier.from_quantity.value() > size)
        .min_by_key(|tier| tier.from_quantity)
        .copied()
}

fn from_quantity(text: &str) -> Option<Quantity> {
    let quantity = Quantity::parse(text).ok()?;
    (quantity.value() > Decimal::ZERO).then_some(quantity)
}

fn tier(index: usize, input: &TierInput, errors: &mut Errors) -> Option<Tier> {
    let field = |name: &str| format!("line.tiers[{index}].{name}");
    let quantity = from_quantity(&input.from_quantity);
    if quantity.is_none() {
        errors.push(
            field("from_quantity"),
            INVALID_QUANTITY,
            "Quantity is invalid",
        );
    }
    let price = UnitPrice::parse(&input.unit_price, Currency::Eur).ok();
    if price.is_none() {
        errors.push(field("unit_price"), INVALID_PRICE, "Unit price is invalid");
    }
    Some(Tier {
        from_quantity: quantity?,
        unit_price: price?,
    })
}

fn ascending(tiers: &[Option<Tier>]) -> bool {
    let quantities: Vec<Quantity> = tiers.iter().flatten().map(|t| t.from_quantity).collect();
    quantities.windows(2).all(|pair| pair[0] < pair[1])
}

pub(crate) fn validate_tiers(
    input: &[TierInput],
    kind: Option<LineKind>,
    errors: &mut Errors,
) -> Option<Vec<Tier>> {
    if input.is_empty() {
        return Some(Vec::new());
    }
    if kind == Some(LineKind::Discount) {
        return errors.check(NOT_ALLOWED, None);
    }
    if input.len() > MAX_TIERS {
        return errors.check(TOO_MANY, None);
    }
    let parsed: Vec<Option<Tier>> = input
        .iter()
        .enumerate()
        .map(|(index, input)| tier(index, input, errors))
        .collect();
    errors.check(NOT_ASCENDING, ascending(&parsed).then_some(()))?;
    parsed.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(text: &str) -> Quantity {
        Quantity::parse(text).unwrap()
    }

    fn p(text: &str) -> UnitPrice {
        UnitPrice::parse(text, Currency::Eur).unwrap()
    }

    fn tiers(pairs: &[(&str, &str)]) -> Vec<Tier> {
        let tier = |(quantity, price): &(&str, &str)| Tier {
            from_quantity: q(quantity),
            unit_price: p(price),
        };
        pairs.iter().map(tier).collect()
    }

    fn staffel() -> Vec<Tier> {
        tiers(&[("100", "0.90"), ("1000", "0.75")])
    }

    fn effective(quantity: &str, list: &[Tier]) -> String {
        plain(effective_unit_price(q(quantity), p("1.00"), list).amount())
    }

    fn next(quantity: &str, list: &[Tier]) -> Option<String> {
        next_tier(q(quantity), list).map(|tier| plain(tier.from_quantity.value()))
    }

    #[test]
    fn the_exact_boundary_takes_that_tier() {
        assert_eq!(effective("100", &staffel()), "0.9");
        assert_eq!(effective("1000", &staffel()), "0.75");
        assert_eq!(next("100", &staffel()), Some("1000".into()));
        assert_eq!(next("1000", &staffel()), None);
    }

    #[test]
    fn a_quantity_between_tiers_takes_the_lower_one() {
        assert_eq!(effective("250", &staffel()), "0.9");
        assert_eq!(effective("999.9999", &staffel()), "0.9");
        assert_eq!(next("250", &staffel()), Some("1000".into()));
        assert_eq!(next("999.9999", &staffel()), Some("1000".into()));
    }

    #[test]
    fn a_quantity_below_the_first_tier_keeps_the_base_price() {
        assert_eq!(effective("99", &staffel()), "1");
        assert_eq!(effective("99.9999", &staffel()), "1");
        assert_eq!(effective("0", &staffel()), "1");
        assert_eq!(next("99", &staffel()), Some("100".into()));
        assert_eq!(next("0", &staffel()), Some("100".into()));
    }

    #[test]
    fn a_quantity_above_the_last_tier_takes_the_last_one() {
        assert_eq!(effective("1000.0001", &staffel()), "0.75");
        assert_eq!(effective("50000", &staffel()), "0.75");
        assert_eq!(next("50000", &staffel()), None);
    }

    #[test]
    fn a_negative_quantity_uses_its_absolute_value() {
        assert_eq!(effective("-250", &staffel()), "0.9");
        assert_eq!(effective("-1000", &staffel()), "0.75");
        assert_eq!(effective("-99", &staffel()), "1");
        assert_eq!(next("-250", &staffel()), Some("1000".into()));
        assert_eq!(next("-100", &staffel()), Some("1000".into()));
    }

    #[test]
    fn an_empty_tier_list_keeps_the_base_price() {
        assert_eq!(effective("250", &[]), "1");
        assert_eq!(effective("-5", &[]), "1");
        assert_eq!(next("250", &[]), None);
    }

    #[test]
    fn the_order_of_the_tier_list_does_not_matter() {
        let reversed: Vec<Tier> = staffel().into_iter().rev().collect();
        assert_eq!(effective("1500", &reversed), "0.75");
        assert_eq!(effective("250", &reversed), "0.9");
        assert_eq!(next("50", &reversed), Some("100".into()));
        assert_eq!(next("250", &reversed), Some("1000".into()));
    }

    #[test]
    fn tiers_render_as_canonical_strings() {
        let tier = tiers(&[("100.0000", "0.9000")])[0];
        let expected = LineTier {
            from_quantity: "100".into(),
            unit_price: "0.9".into(),
        };
        assert_eq!(tier.view(), expected);
        let audit = json!({ "from_quantity": "100", "unit_price": "0.9" });
        assert_eq!(tier.audit(), audit);
        assert_eq!(MAX_TIERS, 20);
    }
}
