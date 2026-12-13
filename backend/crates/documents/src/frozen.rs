use std::str::FromStr;

use db::DbError;
use kernel::codes::AMOUNT_TOO_LARGE;
use kernel::money::{Money, MoneyError};
use kernel::{AppError, AppResult, FieldError};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::due::source_amount;
use crate::model::DocumentTotals;
use crate::view::{computed, load_lines, within_limits};

pub const DRAFT: &str = "draft";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrozenTotals {
    #[serde(flatten)]
    pub totals: DocumentTotals,
    pub optional_net: String,
}

pub fn missing_totals() -> AppError {
    AppError::Internal("document without frozen totals".into())
}

pub fn amount_too_large() -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: "lines".into(),
            code: AMOUNT_TOO_LARGE,
            detail: None,
            message: "This amount is too large. The maximum is 999,999,999.99.".into(),
        }],
    }
}

pub(crate) fn stored(frozen: Option<String>) -> AppResult<FrozenTotals> {
    let text = frozen.ok_or_else(missing_totals)?;
    serde_json::from_str(&text)
        .map_err(|error| AppError::Internal(format!("stored totals are invalid: {error}")))
}

pub(crate) fn frozen_amount(frozen_payable: Option<Decimal>) -> AppResult<Money> {
    source_amount(frozen_payable.ok_or_else(missing_totals)?)
}

pub(crate) fn amount_of(text: &str) -> AppResult<Money> {
    let value = Decimal::from_str(text)
        .map_err(|error| AppError::Internal(format!("stored amount is invalid: {error}")))?;
    source_amount(value)
}

pub(crate) fn checked(result: Result<bool, MoneyError>) -> AppResult<()> {
    match result {
        Ok(true) => Ok(()),
        Ok(false) | Err(MoneyError::Overflow) => Err(amount_too_large()),
        Err(error) => Err(error.into()),
    }
}

async fn discount_of(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<i32>> {
    let discount: Option<Option<i32>> =
        sqlx::query_scalar("SELECT discount_basis_points FROM documents WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await
            .map_err(DbError::from)?;
    discount.ok_or(AppError::NotFound)
}

pub async fn freeze(conn: &mut PgConnection, id: Uuid) -> AppResult<Value> {
    let discount = discount_of(&mut *conn, id).await?;
    let lines = load_lines(conn, &[id]).await?;
    serde_json::to_value(computed(discount, &lines)?)
        .map_err(|error| AppError::Internal(error.to_string()))
}

pub async fn ensure_within_limits(conn: &mut PgConnection, id: Uuid) -> AppResult<()> {
    let discount = discount_of(&mut *conn, id).await?;
    let lines = load_lines(conn, &[id]).await?;
    checked(within_limits(discount, &lines))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kernel::money::Currency;
    use serde_json::json;

    #[test]
    fn stored_totals_parse_or_fail_as_internal_errors() {
        let value = json!({
            "lines_net": "10.00", "allowance_total": "0.00", "tax_exclusive": "10.00",
            "vat_total": "2.10", "payable": "12.10", "optional_net": "5.00",
            "breakdown": [{ "category": "S", "basis_points": 2100, "lines_net": "10.00",
                "allowance": "0.00", "taxable": "10.00", "tax": "2.10" }],
        });
        let parsed = stored(Some(value.to_string())).unwrap();
        assert_eq!(serde_json::to_value(&parsed).unwrap(), value);
        assert_eq!(parsed.totals.payable, "12.10");
        assert_eq!(parsed.optional_net, "5.00");
        assert_eq!(stored(None).unwrap_err(), missing_totals());
        assert_eq!(
            missing_totals(),
            AppError::Internal("document without frozen totals".into())
        );
        let broken = stored(Some("{}".into())).unwrap_err();
        assert_eq!(broken.code(), "internal");
        assert_ne!(broken, missing_totals());
    }

    #[test]
    fn stored_amounts_become_money() {
        let eur = |cents| Money::from_cents(cents, Currency::Eur);
        assert_eq!(
            frozen_amount(Some(Decimal::new(-12_345, 2))),
            Ok(eur(-12_345))
        );
        assert_eq!(frozen_amount(None), Err(missing_totals()));
        assert_eq!(amount_of("176.23"), Ok(eur(17_623)));
        assert_eq!(amount_of("x").unwrap_err().code(), "internal");
    }

    #[test]
    fn only_amounts_within_the_maximum_pass() {
        assert_eq!(checked(Ok(true)), Ok(()));
        assert_eq!(checked(Ok(false)), Err(amount_too_large()));
        assert_eq!(checked(Err(MoneyError::Overflow)), Err(amount_too_large()));
        let invalid = checked(Err(MoneyError::InvalidPrice)).unwrap_err();
        assert_eq!(invalid.code(), "invalid_price");
        let expected = AppError::Validation {
            fields: vec![FieldError {
                field: "lines".into(),
                code: AMOUNT_TOO_LARGE,
                detail: None,
                message: "This amount is too large. The maximum is 999,999,999.99.".into(),
            }],
        };
        assert_eq!(amount_too_large(), expected);
        assert_eq!(AMOUNT_TOO_LARGE.as_str(), "amount_too_large");
        assert_eq!(DRAFT, "draft");
    }
}
