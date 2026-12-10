use rust_decimal::{Decimal, RoundingStrategy};

use super::{Currency, MoneyError};

const MAX_SCALE: u32 = 4;
const MAX_QUANTITY: i64 = 1_000_000_000;
const MAX_PRICE: i64 = 10_000_000_000;

fn is_strict_number(text: &str) -> bool {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = match unsigned.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (unsigned, None),
    };
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    digits(whole) && fraction.is_none_or(digits)
}

fn within(value: Decimal, max: i64) -> bool {
    value.normalize().scale() <= MAX_SCALE && value.abs() <= Decimal::from(max)
}

fn checked(value: Decimal, max: i64, error: MoneyError) -> Result<Decimal, MoneyError> {
    if within(value, max) {
        Ok(value)
    } else {
        Err(error)
    }
}

fn parse_strict(text: &str, max: i64, error: MoneyError) -> Result<Decimal, MoneyError> {
    if !is_strict_number(text) {
        return Err(error);
    }
    let value = Decimal::from_str_exact(text).map_err(|_| error)?;
    checked(value, max, error)
}

pub fn round_to_cents(value: Decimal) -> Result<i64, MoneyError> {
    let rounded = value.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    let cents = rounded
        .checked_mul(Decimal::ONE_HUNDRED)
        .ok_or(MoneyError::Overflow)?;
    i64::try_from(cents).map_err(|_| MoneyError::Overflow)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Quantity(Decimal);

impl Quantity {
    pub fn parse(text: &str) -> Result<Self, MoneyError> {
        parse_strict(text, MAX_QUANTITY, MoneyError::InvalidQuantity).map(Self)
    }

    pub fn from_decimal(value: Decimal) -> Result<Self, MoneyError> {
        checked(value, MAX_QUANTITY, MoneyError::InvalidQuantity).map(Self)
    }

    pub fn value(self) -> Decimal {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UnitPrice {
    amount: Decimal,
    currency: Currency,
}

impl UnitPrice {
    pub fn parse(text: &str, currency: Currency) -> Result<Self, MoneyError> {
        let amount = parse_strict(text, MAX_PRICE, MoneyError::InvalidPrice)?;
        Ok(Self { amount, currency })
    }

    pub fn from_decimal(amount: Decimal, currency: Currency) -> Result<Self, MoneyError> {
        let amount = checked(amount, MAX_PRICE, MoneyError::InvalidPrice)?;
        Ok(Self { amount, currency })
    }

    pub fn amount(self) -> Decimal {
        self.amount
    }

    pub fn currency(self) -> Currency {
        self.currency
    }
}
