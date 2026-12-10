use rust_decimal::Decimal;

use super::MoneyError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Currency {
    Eur,
}

impl Currency {
    pub fn code(self) -> &'static str {
        match self {
            Currency::Eur => "EUR",
        }
    }

    pub fn minor_units(self) -> u32 {
        match self {
            Currency::Eur => 2,
        }
    }
}

pub(crate) fn ensure_same(left: Currency, right: Currency) -> Result<(), MoneyError> {
    if left == right {
        Ok(())
    } else {
        Err(MoneyError::CurrencyMismatch)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Money {
    cents: i64,
    currency: Currency,
}

impl Money {
    pub fn from_cents(cents: i64, currency: Currency) -> Self {
        Self { cents, currency }
    }

    pub fn zero(currency: Currency) -> Self {
        Self::from_cents(0, currency)
    }

    pub fn cents(self) -> i64 {
        self.cents
    }

    pub fn currency(self) -> Currency {
        self.currency
    }

    pub fn checked_add(self, other: Money) -> Result<Money, MoneyError> {
        ensure_same(self.currency, other.currency)?;
        let cents = self
            .cents
            .checked_add(other.cents)
            .ok_or(MoneyError::Overflow)?;
        Ok(Self::from_cents(cents, self.currency))
    }

    pub fn checked_sub(self, other: Money) -> Result<Money, MoneyError> {
        ensure_same(self.currency, other.currency)?;
        let cents = self
            .cents
            .checked_sub(other.cents)
            .ok_or(MoneyError::Overflow)?;
        Ok(Self::from_cents(cents, self.currency))
    }

    pub fn checked_neg(self) -> Result<Money, MoneyError> {
        let cents = self.cents.checked_neg().ok_or(MoneyError::Overflow)?;
        Ok(Self::from_cents(cents, self.currency))
    }

    pub fn sum<I>(iter: I, currency: Currency) -> Result<Money, MoneyError>
    where
        I: IntoIterator<Item = Money>,
    {
        iter.into_iter()
            .try_fold(Self::zero(currency), |total, money| {
                total.checked_add(money)
            })
    }

    pub fn to_plain_string(self) -> String {
        Decimal::new(self.cents, self.currency.minor_units()).to_string()
    }
}
