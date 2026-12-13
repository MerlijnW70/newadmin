use kernel::AppResult;
use kernel::codes::INVALID_KIND;
use kernel::money::{Quantity, UnitPrice};
use rust_decimal::Decimal;

use crate::codes::{DISCOUNT_MUST_BE_NEGATIVE, OPTIONAL_NOT_ALLOWED};
use crate::model::{LineInput, Period, ValidLine};
use crate::tiers::{Tier, TierMode, validate_package, validate_tiers};
use crate::validate::{Errors, Spec, line_rules, period};

pub const QUOTE: &str = "quote";

const KIND: Spec = (
    "line.kind",
    INVALID_KIND,
    "Line kind must be item or discount",
);
const NEGATIVE: Spec = (
    "line.unit_price",
    DISCOUNT_MUST_BE_NEGATIVE,
    "A discount line needs a negative unit price",
);
const OPTIONAL: Spec = (
    "line.optional",
    OPTIONAL_NOT_ALLOWED,
    "Only item lines on a quote can be optional",
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Descriptions {
    Required,
    MayBeEmpty,
}

impl Descriptions {
    pub fn minimum(self) -> usize {
        match self {
            Descriptions::Required => 1,
            Descriptions::MayBeEmpty => 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Item,
    Discount,
}

impl LineKind {
    pub fn parse(value: &str) -> Option<LineKind> {
        match value {
            "item" => Some(LineKind::Item),
            "discount" => Some(LineKind::Discount),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            LineKind::Item => "item",
            LineKind::Discount => "discount",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Extras {
    pub(crate) kind: LineKind,
    pub(crate) optional: bool,
    pub(crate) tiers: Vec<Tier>,
    pub(crate) tier_mode: TierMode,
    pub(crate) package: Option<Tier>,
    pub(crate) period: Option<Period>,
}

fn priced_right(kind: Option<LineKind>, unit_price: Option<UnitPrice>) -> bool {
    let positive = unit_price.is_some_and(|price| price.amount() >= Decimal::ZERO);
    !(kind == Some(LineKind::Discount) && positive)
}

fn optional_allowed(kind: Option<LineKind>, document_kind: Option<&str>) -> bool {
    kind != Some(LineKind::Discount) && document_kind.is_none_or(|kind| kind == QUOTE)
}

pub(crate) fn extras(
    input: &LineInput,
    unit_price: Option<UnitPrice>,
    quantity: Option<Quantity>,
    document_kind: Option<&str>,
    errors: &mut Errors,
) -> Option<Extras> {
    let kind = LineKind::parse(input.kind.as_deref().unwrap_or("item"));
    let kind = errors.check(KIND, kind);
    let priced = errors.check(NEGATIVE, priced_right(kind, unit_price).then_some(()));
    let optional = input.optional.unwrap_or(false);
    let allowed = !optional || optional_allowed(kind, document_kind);
    let optional = errors.check(OPTIONAL, allowed.then_some(optional));
    let tiers = validate_tiers(input.tiers.as_deref().unwrap_or_default(), kind, errors);
    let tier_mode = input.tier_mode.unwrap_or_default();
    let package = validate_package(tier_mode, quantity, tiers.as_deref(), errors);
    let period = period(input.period.as_ref(), kind, errors);
    priced?;
    Some(Extras {
        kind: kind?,
        optional: optional?,
        tiers: tiers?,
        tier_mode,
        package: package?,
        period: period?,
    })
}

pub fn validate_line_for(document_kind: Option<&str>, input: &LineInput) -> AppResult<ValidLine> {
    validate_line_with(document_kind, input, Descriptions::Required)
}

pub fn validate_line_with(
    document_kind: Option<&str>,
    input: &LineInput,
    descriptions: Descriptions,
) -> AppResult<ValidLine> {
    line_rules(input, document_kind, descriptions)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codes::{
        PACKAGE_NEEDS_TIERS, PACKAGE_QUANTITY_NOT_A_TIER, PERIOD_NOT_ALLOWED, TIERS_NOT_ALLOWED,
        TIERS_NOT_ASCENDING, TOO_MANY_TIERS,
    };
    use crate::model::{LineVat, PeriodInput, TierInput};
    use crate::validate::validate_line;
    use kernel::AppError;
    use kernel::Code;
    use kernel::codes::{INVALID_LENGTH, INVALID_PRICE, INVALID_QUANTITY};
    use kernel::money::{Currency, Quantity};

    type Found = Vec<(String, Code)>;

    fn line(edit: impl Fn(&mut LineInput)) -> LineInput {
        let mut input = LineInput::item(
            "Work",
            "250",
            "piece",
            "1.00",
            LineVat {
                category: "S".into(),
                basis_points: 2100,
            },
        );
        edit(&mut input);
        input
    }

    fn tiers(pairs: &[(&str, &str)]) -> Option<Vec<TierInput>> {
        let tier = |(quantity, price): &(&str, &str)| TierInput {
            from_quantity: quantity.to_string(),
            unit_price: price.to_string(),
        };
        Some(pairs.iter().map(tier).collect())
    }

    fn errors(kind: Option<&str>, input: LineInput) -> Found {
        let AppError::Validation { fields } = validate_line_for(kind, &input).unwrap_err() else {
            unreachable!()
        };
        fields.into_iter().map(|f| (f.field, f.code)).collect()
    }

    fn pairs(expected: &[(&str, Code)]) -> Found {
        expected.iter().map(|(f, c)| (f.to_string(), *c)).collect()
    }

    fn discount(price: &str) -> LineInput {
        line(|i| {
            i.kind = Some("discount".into());
            i.unit_price = price.into();
        })
    }

    #[test]
    fn empty_descriptions_are_an_explicit_option() {
        assert_eq!(Descriptions::Required.minimum(), 1);
        assert_eq!(Descriptions::MayBeEmpty.minimum(), 0);
        for text in ["", "   "] {
            let empty = line(|i| i.description = text.into());
            let valid = validate_line_with(Some("invoice"), &empty, Descriptions::MayBeEmpty);
            assert_eq!(valid.unwrap().description, "");
            let required = errors(Some("invoice"), empty.clone());
            assert_eq!(required, pairs(&[("line.description", INVALID_LENGTH)]));
            let found = validate_line_with(Some("invoice"), &empty, Descriptions::Required);
            assert_eq!(found, validate_line_for(Some("invoice"), &empty));
        }
        let long = line(|i| i.description = "x".repeat(2001));
        let found = validate_line_with(None, &long, Descriptions::MayBeEmpty).unwrap_err();
        assert_eq!(found.code(), "validation_failed");
        let optional = line(|i| i.optional = Some(true));
        assert!(validate_line_with(Some("invoice"), &optional, Descriptions::MayBeEmpty).is_err());
        assert!(validate_line_with(Some("quote"), &optional, Descriptions::MayBeEmpty).is_ok());
    }

    #[test]
    fn line_kinds_parse_and_render() {
        for kind in [LineKind::Item, LineKind::Discount] {
            assert_eq!(LineKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(LineKind::Item.as_str(), "item");
        assert_eq!(LineKind::Discount.as_str(), "discount");
        for bad in ["", "Item", "credit", " item"] {
            assert_eq!(LineKind::parse(bad), None);
        }
        assert_eq!(QUOTE, "quote");
    }

    #[test]
    fn omitted_extras_default_to_a_plain_item_line() {
        let valid = validate_line_for(Some("invoice"), &line(|_| {})).unwrap();
        assert_eq!(valid.kind, LineKind::Item);
        assert!(!valid.optional);
        assert!(valid.tiers.is_empty());
        assert_eq!(validate_line(&line(|_| {})), Ok(valid));
        let empty = line(|i| i.tiers = Some(Vec::new()));
        assert!(
            validate_line_for(Some("quote"), &empty)
                .unwrap()
                .tiers
                .is_empty()
        );
        let bad = line(|i| i.kind = Some("credit".into()));
        assert_eq!(errors(None, bad), pairs(&[("line.kind", INVALID_KIND)]));
    }

    #[test]
    fn discount_lines_need_a_negative_price() {
        let valid = validate_line_for(Some("invoice"), &discount("-50.00")).unwrap();
        assert_eq!(valid.kind, LineKind::Discount);
        assert_eq!(valid.unit_price.amount().to_string(), "-50.00");
        for bad in ["50.00", "0", "0.0001"] {
            let expected = pairs(&[("line.unit_price", DISCOUNT_MUST_BE_NEGATIVE)]);
            assert_eq!(errors(Some("invoice"), discount(bad)), expected, "{bad}");
        }
        let unparsed = errors(None, discount("x"));
        assert_eq!(unparsed, pairs(&[("line.unit_price", INVALID_PRICE)]));
        let item = validate_line_for(None, &line(|i| i.unit_price = "-5".into()));
        assert_eq!(item.unwrap().kind, LineKind::Item);
    }

    #[test]
    fn only_item_lines_on_a_quote_are_optional() {
        let optional = line(|i| i.optional = Some(true));
        assert!(
            validate_line_for(Some("quote"), &optional)
                .unwrap()
                .optional
        );
        assert!(validate_line_for(None, &optional).unwrap().optional);
        let expected = pairs(&[("line.optional", OPTIONAL_NOT_ALLOWED)]);
        assert_eq!(errors(Some("invoice"), optional.clone()), expected);
        let both = LineInput {
            optional: Some(true),
            ..discount("-5")
        };
        assert_eq!(errors(Some("quote"), both), expected);
        let off = LineInput {
            optional: Some(false),
            ..discount("-5")
        };
        assert!(!validate_line_for(Some("invoice"), &off).unwrap().optional);
        let unknown = line(|i| {
            i.kind = Some("x".into());
            i.optional = Some(true);
        });
        let found = errors(Some("quote"), unknown);
        assert_eq!(found, pairs(&[("line.kind", INVALID_KIND)]));
    }

    #[test]
    fn tiers_are_parsed_in_input_order() {
        let input = line(|i| i.tiers = tiers(&[("100", "0.90"), ("1000.5", "-0.75")]));
        let valid = validate_line_for(Some("invoice"), &input).unwrap();
        let found: Vec<_> = valid.tiers.iter().map(|t| t.audit()).collect();
        let expected = [
            serde_json::json!({ "from_quantity": "100", "unit_price": "0.9" }),
            serde_json::json!({ "from_quantity": "1000.5", "unit_price": "-0.75" }),
        ];
        assert_eq!(found, expected);
        assert_eq!(
            valid.tiers[0].from_quantity,
            Quantity::parse("100").unwrap()
        );
        assert_eq!(valid.tiers[1].unit_price.currency(), Currency::Eur);
    }

    #[test]
    fn every_tier_error_is_collected_with_its_index() {
        let input = line(|i| {
            i.tiers = tiers(&[("100", "0.90"), ("100", "0.80"), ("0", "1"), ("x", "y")]);
        });
        let expected = pairs(&[
            ("line.tiers[2].from_quantity", INVALID_QUANTITY),
            ("line.tiers[3].from_quantity", INVALID_QUANTITY),
            ("line.tiers[3].unit_price", INVALID_PRICE),
            ("line.tiers", TIERS_NOT_ASCENDING),
        ]);
        assert_eq!(errors(None, input), expected);
        for bad in ["-1", "0.0000", "1,5", "0.00001"] {
            let input = line(|i| i.tiers = tiers(&[(bad, "1")]));
            let expected = pairs(&[("line.tiers[0].from_quantity", INVALID_QUANTITY)]);
            assert_eq!(errors(None, input), expected, "{bad}");
        }
        let input = line(|i| i.tiers = tiers(&[("5", "1"), ("1", "1")]));
        let expected = pairs(&[("line.tiers", TIERS_NOT_ASCENDING)]);
        assert_eq!(errors(None, input), expected);
        let input = line(|i| i.tiers = tiers(&[("0.0001", "1"), ("1", "1")]));
        assert_eq!(validate_line(&input).unwrap().tiers.len(), 2);
    }

    #[test]
    fn at_most_twenty_tiers_and_only_on_item_lines() {
        let quantities: Vec<String> = (1..=21).map(|n| n.to_string()).collect();
        let many: Vec<(&str, &str)> = quantities.iter().map(|q| (q.as_str(), "1")).collect();
        let twenty = line(|i| i.tiers = tiers(&many[..20]));
        assert_eq!(validate_line(&twenty).unwrap().tiers.len(), 20);
        let input = line(|i| i.tiers = tiers(&many));
        let expected = pairs(&[("line.tiers", TOO_MANY_TIERS)]);
        assert_eq!(errors(None, input), expected);
        let input = LineInput {
            tiers: tiers(&[("10", "-1")]),
            ..discount("-5")
        };
        let expected = pairs(&[("line.tiers", TIERS_NOT_ALLOWED)]);
        assert_eq!(errors(None, input), expected);
    }

    #[test]
    fn extra_errors_follow_the_line_errors_in_order() {
        let input = line(|i| {
            i.description = String::new();
            i.kind = Some("discount".into());
            i.unit_price = "5".into();
            i.optional = Some(true);
            i.tiers = tiers(&[("1", "1")]);
        });
        let expected = pairs(&[
            ("line.description", INVALID_LENGTH),
            ("line.unit_price", DISCOUNT_MUST_BE_NEGATIVE),
            ("line.optional", OPTIONAL_NOT_ALLOWED),
            ("line.tiers", TIERS_NOT_ALLOWED),
        ]);
        assert_eq!(errors(Some("invoice"), input), expected);
    }

    fn package(quantity: &str) -> LineInput {
        line(|i| {
            i.quantity = quantity.into();
            i.tier_mode = Some(TierMode::Package);
            i.tiers = tiers(&[("500", "95.00"), ("1000", "135.00")]);
        })
    }

    #[test]
    fn a_package_line_takes_the_price_of_its_package() {
        let valid = validate_line_for(Some("quote"), &package("1000")).unwrap();
        assert_eq!(valid.tier_mode, TierMode::Package);
        assert_eq!(
            valid.unit_price,
            UnitPrice::parse("135", Currency::Eur).unwrap()
        );
        assert_eq!(valid.tiers.len(), 2);
        let unit = line(|i| i.tiers = tiers(&[("500", "95.00")]));
        let valid = validate_line_for(Some("quote"), &unit).unwrap();
        assert_eq!(valid.tier_mode, TierMode::Unit);
        assert_eq!(
            valid.unit_price,
            UnitPrice::parse("1", Currency::Eur).unwrap()
        );
        let not_a_tier = pairs(&[("line.quantity", PACKAGE_QUANTITY_NOT_A_TIER)]);
        assert_eq!(errors(None, package("1200")), not_a_tier);
        let mut bare = package("1000");
        bare.tiers = Some(Vec::new());
        let needs = pairs(&[("line.tiers", PACKAGE_NEEDS_TIERS)]);
        assert_eq!(errors(None, bare), needs);
        let mut broken = package("1000");
        broken.quantity = "x".into();
        assert_eq!(
            errors(None, broken),
            pairs(&[("line.quantity", INVALID_QUANTITY)])
        );
        let mut unordered = package("1000");
        unordered.tiers = tiers(&[("1000", "135.00"), ("500", "95.00")]);
        let expected = pairs(&[("line.tiers", TIERS_NOT_ASCENDING)]);
        assert_eq!(errors(None, unordered), expected);
    }

    #[test]
    fn a_discount_line_has_no_period_and_no_package() {
        let dated = LineInput {
            period: Some(PeriodInput {
                start: Some("2026-03-01".into()),
                end: None,
                label: None,
            }),
            ..discount("-5")
        };
        let expected = pairs(&[("line.period", PERIOD_NOT_ALLOWED)]);
        assert_eq!(errors(None, dated.clone()), expected);
        let item = LineInput {
            kind: None,
            unit_price: "5".into(),
            ..dated
        };
        assert!(validate_line_for(None, &item).unwrap().period.is_some());
        let packaged = LineInput {
            tier_mode: Some(TierMode::Package),
            tiers: tiers(&[("1", "-5")]),
            ..discount("-5")
        };
        assert_eq!(
            errors(None, packaged),
            pairs(&[("line.tiers", TIERS_NOT_ALLOWED)])
        );
    }
}
