use super::Money;

pub const MAX_AMOUNT_CENTS: i64 = 99_999_999_999;

pub fn within_limit(amount: Money) -> bool {
    amount
        .cents()
        .checked_abs()
        .is_some_and(|cents| cents <= MAX_AMOUNT_CENTS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::money::Currency;

    fn eur(cents: i64) -> Money {
        Money::from_cents(cents, Currency::Eur)
    }

    #[test]
    fn the_maximum_holds_in_both_directions() {
        assert_eq!(MAX_AMOUNT_CENTS, 99_999_999_999);
        for cents in [0, 1, -1, MAX_AMOUNT_CENTS, -MAX_AMOUNT_CENTS] {
            assert!(within_limit(eur(cents)), "{cents}");
        }
        for cents in [
            MAX_AMOUNT_CENTS + 1,
            -MAX_AMOUNT_CENTS - 1,
            i64::MAX,
            i64::MIN,
        ] {
            assert!(!within_limit(eur(cents)), "{cents}");
        }
    }
}
