use kernel::codes::{INVALID_PRICE, INVALID_QUANTITY};
use kernel::money::{Currency, Money, MoneyError, Quantity, UnitPrice, line_net};
use kernel::{AppError, Code, FieldError};
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

use crate::codes::{
    PACKAGE_NEEDS_TIERS, PACKAGE_QUANTITY_NOT_A_TIER, TIERS_NOT_ALLOWED, TIERS_NOT_ASCENDING,
    TOO_MANY_TIERS,
};
use crate::extras::LineKind;
use crate::model::{LineTier, TierInput};
use crate::validate::{Errors, Spec};
use crate::view::plain;

pub const MAX_TIERS: usize = 20;
pub const UNIT_PRICE_DECIMALS: u32 = 4;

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
const NEEDS_TIERS: Spec = (
    "line.tiers",
    PACKAGE_NEEDS_TIERS,
    "A package price needs at least one package",
);
const NOT_A_TIER: Spec = (
    "line.quantity",
    PACKAGE_QUANTITY_NOT_A_TIER,
    "Choose one of the package quantities",
);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TierMode {
    #[default]
    Unit,
    Package,
}

impl TierMode {
    pub fn as_str(self) -> &'static str {
        match self {
            TierMode::Unit => "unit",
            TierMode::Package => "package",
        }
    }

    pub fn parse(value: &str) -> Option<TierMode> {
        [TierMode::Unit, TierMode::Package]
            .into_iter()
            .find(|mode| mode.as_str() == value)
    }
}

impl TryFrom<String> for TierMode {
    type Error = AppError;

    fn try_from(value: String) -> Result<TierMode, AppError> {
        TierMode::parse(&value)
            .ok_or_else(|| AppError::Internal(format!("stored tier mode is invalid: {value}")))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pricing {
    pub net: Money,
    pub effective: UnitPrice,
}

impl Errors {
    fn push(&mut self, field: String, code: Code, message: &str) {
        self.0.push(FieldError::new(field, code, message));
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

pub fn package_tier(quantity: Quantity, tiers: &[Tier]) -> Option<Tier> {
    let size = quantity.value().abs();
    tiers
        .iter()
        .find(|tier| tier.from_quantity.value() == size)
        .copied()
}

pub fn package_unit_price(quantity: Quantity, package: UnitPrice) -> Result<UnitPrice, MoneyError> {
    let size = quantity.value().abs();
    let exact = package
        .amount()
        .checked_div(size)
        .ok_or(MoneyError::InvalidQuantity)?;
    let strategy = RoundingStrategy::MidpointAwayFromZero;
    let rounded = exact.round_dp_with_strategy(UNIT_PRICE_DECIMALS, strategy);
    UnitPrice::from_decimal(rounded, package.currency())
}

pub fn pricing(
    mode: TierMode,
    quantity: Quantity,
    unit_price: UnitPrice,
    tiers: &[Tier],
) -> Result<Pricing, MoneyError> {
    match mode {
        TierMode::Unit => {
            let effective = effective_unit_price(quantity, unit_price, tiers);
            Ok(Pricing {
                net: line_net(quantity, effective)?,
                effective,
            })
        }
        TierMode::Package => {
            let package = package_tier(quantity, tiers).ok_or(MoneyError::InvalidQuantity)?;
            let negative = quantity.value() < Decimal::ZERO;
            let sign = if negative {
                Decimal::NEGATIVE_ONE
            } else {
                Decimal::ONE
            };
            let sign = Quantity::from_decimal(sign)?;
            Ok(Pricing {
                net: line_net(sign, package.unit_price)?,
                effective: package_unit_price(quantity, package.unit_price)?,
            })
        }
    }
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
    quantities
        .windows(2)
        .all(|pair| matches!(pair, [lower, higher] if lower < higher))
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

pub(crate) fn validate_package(
    mode: TierMode,
    quantity: Option<Quantity>,
    tiers: Option<&[Tier]>,
    errors: &mut Errors,
) -> Option<Option<Tier>> {
    if mode == TierMode::Unit {
        return Some(None);
    }
    let tiers = tiers?;
    if tiers.is_empty() {
        return errors.check(NEEDS_TIERS, None);
    }
    let found = package_tier(quantity?, tiers);
    errors.check(NOT_A_TIER, found).map(Some)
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

    fn packages() -> Vec<Tier> {
        tiers(&[("500", "95.00"), ("1000", "135.00"), ("2500", "195.00")])
    }

    fn eur(cents: i64) -> Money {
        Money::from_cents(cents, Currency::Eur)
    }

    #[test]
    fn tier_modes_have_fixed_names() {
        for (mode, name) in [(TierMode::Unit, "unit"), (TierMode::Package, "package")] {
            assert_eq!(mode.as_str(), name);
            assert_eq!(TierMode::parse(name), Some(mode));
            assert_eq!(TierMode::try_from(name.to_string()), Ok(mode));
            assert_eq!(serde_json::to_value(mode).unwrap(), name);
        }
        assert_eq!(TierMode::default(), TierMode::Unit);
        assert_eq!(TierMode::parse("Package"), None);
        let broken = AppError::Internal("stored tier mode is invalid: x".into());
        assert_eq!(TierMode::try_from("x".to_string()), Err(broken));
        assert_eq!(<TierMode as ToSchema>::name(), "TierMode");
        assert_eq!(UNIT_PRICE_DECIMALS, 4);
    }

    #[test]
    fn packages_match_the_absolute_quantity_exactly() {
        let list = packages();
        assert_eq!(package_tier(q("1000"), &list), Some(list[1]));
        assert_eq!(package_tier(q("1000.0000"), &list), Some(list[1]));
        assert_eq!(package_tier(q("-500"), &list), Some(list[0]));
        assert_eq!(package_tier(q("999"), &list), None);
        assert_eq!(package_tier(q("1000"), &[]), None);
        assert_eq!(next("1000", &list), Some("2500".into()));
        assert_eq!(next("2500", &list), None);
    }

    #[test]
    fn a_package_line_costs_its_package_price() {
        let price = |quantity: &str| pricing(TierMode::Package, q(quantity), p("1"), &packages());
        let found = price("1000").unwrap();
        assert_eq!(found.net, eur(13_500));
        assert_eq!(found.effective, p("0.135"));
        let credited = price("-1000").unwrap();
        assert_eq!(credited.net, eur(-13_500));
        assert_eq!(credited.effective, p("0.135"));
        assert_eq!(price("2500").unwrap().effective, p("0.078"));
        assert_eq!(price("1200"), Err(MoneyError::InvalidQuantity));
        let none = pricing(TierMode::Package, q("1000"), p("1"), &[]);
        assert_eq!(none, Err(MoneyError::InvalidQuantity));
        let rounded = tiers(&[("1", "0.005")]);
        let half = pricing(TierMode::Package, q("1"), p("1"), &rounded).unwrap();
        assert_eq!(half.net, eur(1));
    }

    #[test]
    fn unit_mode_keeps_the_tier_price_times_the_quantity() {
        let found = pricing(TierMode::Unit, q("250"), p("1.00"), &staffel()).unwrap();
        assert_eq!(found.net, eur(22_500));
        assert_eq!(found.effective, p("0.90"));
        let base = pricing(TierMode::Unit, q("3"), p("12.50"), &[]).unwrap();
        assert_eq!(
            base,
            Pricing {
                net: eur(3_750),
                effective: p("12.50")
            }
        );
        let refund = pricing(TierMode::Unit, q("-2"), p("12.50"), &[]).unwrap();
        assert_eq!(refund.net, eur(-2_500));
    }

    #[test]
    fn package_unit_prices_round_to_four_decimals_away_from_zero() {
        let unit = |quantity: &str, price: &str| package_unit_price(q(quantity), p(price));
        assert_eq!(unit("3", "1.00"), Ok(p("0.3333")));
        assert_eq!(unit("3", "2.00"), Ok(p("0.6667")));
        assert_eq!(unit("2", "0.0001"), Ok(p("0.0001")));
        assert_eq!(unit("-2", "0.0001"), Ok(p("0.0001")));
        assert_eq!(unit("2", "-0.0001"), Ok(p("-0.0001")));
        assert_eq!(unit("0", "1.00"), Err(MoneyError::InvalidQuantity));
    }
}
