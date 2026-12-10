use std::str::FromStr;

use kernel::money::{VatCategory, VatRate};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, RoundingStrategy};

const STANDARD_NAMES: [&str; 4] = ["vat_high", "vat_low", "vat_low_new", "vat_custom"];

fn basis_points(value: Option<&str>) -> Option<u32> {
    let rate = Decimal::from_str(value?.trim()).ok()?;
    (rate * Decimal::from(10_000))
        .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero)
        .to_u32()
}

fn standard(points: u32) -> Option<VatRate> {
    if points == 0 {
        Some(VatRate::zero())
    } else {
        VatRate::new(VatCategory::Standard, points).ok()
    }
}

pub fn vat_rate(name: &str, value: Option<&str>) -> Option<VatRate> {
    let fixed = |category| VatRate::new(category, 0).ok();
    match name {
        "vat_zero" => fixed(VatCategory::Zero),
        "vat_reverse_charged" => fixed(VatCategory::ReverseCharge),
        "vat_none" => fixed(VatCategory::OutsideScope),
        standard_name if STANDARD_NAMES.contains(&standard_name) => standard(basis_points(value)?),
        _ => None,
    }
}

pub fn fallback_rate(rate: Option<&str>) -> Option<VatRate> {
    standard(basis_points(rate)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(rate: Option<VatRate>) -> (&'static str, u32) {
        let rate = rate.unwrap();
        (rate.category().code(), rate.basis_points())
    }

    #[test]
    fn e4_every_named_type_maps_to_its_category() {
        assert_eq!(pair(vat_rate("vat_high", Some("0.21"))), ("S", 2100));
        assert_eq!(pair(vat_rate("vat_low", Some("0.06"))), ("S", 600));
        assert_eq!(pair(vat_rate("vat_low_new", Some("0.09"))), ("S", 900));
        assert_eq!(pair(vat_rate("vat_custom", Some(" 0.155 "))), ("S", 1550));
        assert_eq!(pair(vat_rate("vat_custom", Some("0.00005"))), ("S", 1));
        assert_eq!(pair(vat_rate("vat_custom", Some("0.000149"))), ("S", 1));
        assert_eq!(pair(vat_rate("vat_custom", Some("1"))), ("S", 10_000));
        assert_eq!(pair(vat_rate("vat_high", Some("0.0"))), ("Z", 0));
        assert_eq!(pair(vat_rate("vat_zero", Some("0.21"))), ("Z", 0));
        assert_eq!(pair(vat_rate("vat_reverse_charged", None)), ("AE", 0));
        assert_eq!(pair(vat_rate("vat_none", Some("0.0"))), ("O", 0));
    }

    #[test]
    fn e4_unparseable_rates_and_names_have_no_rate() {
        for value in [None, Some(""), Some("abc"), Some("-0.21"), Some("1.0001")] {
            assert_eq!(vat_rate("vat_high", value), None, "{value:?}");
        }
        assert_eq!(vat_rate("vat_unknown", Some("0.21")), None);
    }

    #[test]
    fn e4_line_rates_fall_back_to_standard_or_zero() {
        assert_eq!(pair(fallback_rate(Some("0.21"))), ("S", 2100));
        assert_eq!(pair(fallback_rate(Some("0"))), ("Z", 0));
        assert_eq!(fallback_rate(Some("x")), None);
        assert_eq!(fallback_rate(None), None);
    }
}
