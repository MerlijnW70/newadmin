use super::*;
use crate::choice::{not_a_package, not_offered, unknown_line};
use documents::{Tier, TierMode};
use kernel::money::{Currency, Quantity, UnitPrice};

const PACKAGE: Uuid = Uuid::from_u128(1);
const FLYERS: Uuid = Uuid::from_u128(2);
const PLAIN: Uuid = Uuid::from_u128(3);

fn quantity(text: &str) -> Quantity {
    Quantity::parse(text).unwrap()
}

fn tier(from: &str, price: &str) -> Tier {
    Tier {
        from_quantity: quantity(from),
        unit_price: UnitPrice::parse(price, Currency::Eur).unwrap(),
    }
}

fn pick(line_id: Uuid, quantity: &str) -> QuantityChoice {
    QuantityChoice {
        line_id,
        quantity: quantity.into(),
    }
}

fn lines() -> Vec<TieredLine> {
    vec![
        TieredLine {
            line_id: PACKAGE,
            mode: TierMode::Package,
            quantity: quantity("500"),
            tiers: vec![tier("500", "95"), tier("1000", "135")],
        },
        TieredLine {
            line_id: FLYERS,
            mode: TierMode::Unit,
            quantity: quantity("250.00"),
            tiers: vec![tier("500", "0.80"), tier("1000", "0.60")],
        },
        TieredLine {
            line_id: PLAIN,
            mode: TierMode::Unit,
            quantity: quantity("3"),
            tiers: Vec::new(),
        },
    ]
}

fn package(text: &str, price: &str) -> LineChoice {
    LineChoice {
        line_id: PACKAGE,
        quantity: quantity(text),
        price: Some(UnitPrice::parse(price, Currency::Eur).unwrap()),
    }
}

fn flyers(text: &str) -> LineChoice {
    LineChoice {
        line_id: FLYERS,
        quantity: quantity(text),
        price: None,
    }
}

#[test]
fn quoted_quantities_cover_every_line_with_tiers() {
    let expected = vec![pick(PACKAGE, "500"), pick(FLYERS, "250")];
    assert_eq!(quoted(&lines()), expected);
    assert_eq!(quoted(&[]), Vec::new());
}

#[test]
fn complete_choices_fill_in_the_quoted_quantities_in_line_order() {
    let lines = lines();
    let none = complete(&[], &lines);
    assert_eq!(none, Ok(vec![package("500", "95"), flyers("250")]));
    let chosen = complete(&[pick(FLYERS, "1000"), pick(PACKAGE, "1000")], &lines);
    assert_eq!(chosen, Ok(vec![package("1000", "135"), flyers("1000")]));
    let one = complete(&[pick(FLYERS, "500.0")], &lines);
    assert_eq!(one, Ok(vec![package("500", "95"), flyers("500")]));
    assert_eq!(complete(&[], &[]), Ok(Vec::new()));
}

#[test]
fn complete_choices_keep_the_existing_refusals() {
    let lines = lines();
    assert_eq!(complete(&[pick(PLAIN, "3")], &lines), Err(unknown_line()));
    let unknown = complete(&[pick(Uuid::from_u128(9), "1")], &lines);
    assert_eq!(unknown, Err(unknown_line()));
    assert_eq!(complete(&[pick(FLYERS, "750")], &lines), Err(not_offered()));
    assert_eq!(
        complete(&[pick(PACKAGE, "750")], &lines),
        Err(not_a_package())
    );
}

#[test]
fn recorded_quantities_are_plain_numbers() {
    let chosen = [package("1000", "135"), flyers("250.000")];
    let expected = vec![pick(PACKAGE, "1000"), pick(FLYERS, "250")];
    assert_eq!(recorded(&chosen), expected);
    assert_eq!(recorded(&[]), Vec::new());
}

#[test]
fn distinct_keeps_the_first_of_each_id() {
    let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
    assert_eq!(distinct(&[b, a, b, c, a]), vec![b, a, c]);
    assert_eq!(distinct(&[]), Vec::<Uuid>::new());
}

#[test]
fn given_choices_must_match_the_accepted_ones() {
    let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
    assert_eq!(agree(None, &[a]), Ok(()));
    assert_eq!(agree(Some(&[a]), &[a]), Ok(()));
    assert_eq!(agree(Some(&[b, a, b]), &[a, b]), Ok(()));
    assert_eq!(agree(Some(&[]), &[]), Ok(()));
    assert_eq!(agree(Some(&[]), &[a]), Err(choices_differ()));
    assert_eq!(agree(Some(&[a]), &[a, b]), Err(choices_differ()));
    assert_eq!(agree(Some(&[a, b]), &[b]), Err(choices_differ()));
    let accepted = [package("1000", "135"), flyers("250")];
    assert_eq!(agree_quantities(None, &accepted), Ok(()));
    let same = [flyers("250"), package("1000", "135")];
    assert_eq!(agree_quantities(Some(&same), &accepted), Ok(()));
    let other = [flyers("500"), package("1000", "135")];
    assert_eq!(
        agree_quantities(Some(&other), &accepted),
        Err(choices_differ())
    );
    let fewer = [package("1000", "135")];
    assert_eq!(
        agree_quantities(Some(&fewer), &accepted),
        Err(choices_differ())
    );
    let cheaper = [flyers("250"), package("1000", "95")];
    assert_eq!(
        agree_quantities(Some(&cheaper), &accepted),
        Err(choices_differ())
    );
}

#[test]
fn differing_choices_are_a_conflict() {
    let error = choices_differ();
    assert_eq!(error.code(), "choices_differ_from_acceptance");
    assert_eq!(error.status_code(), 409);
}
