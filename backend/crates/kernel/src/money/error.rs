use crate::AppError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MoneyError {
    #[error("amount overflow")]
    Overflow,
    #[error("currency mismatch")]
    CurrencyMismatch,
    #[error("invalid quantity")]
    InvalidQuantity,
    #[error("invalid price")]
    InvalidPrice,
    #[error("invalid VAT rate")]
    InvalidRate,
    #[error("invalid discount")]
    InvalidDiscount,
}

impl From<MoneyError> for AppError {
    fn from(error: MoneyError) -> Self {
        let code = match error {
            MoneyError::Overflow => return AppError::Internal("money arithmetic overflow".into()),
            MoneyError::CurrencyMismatch => "currency_mismatch",
            MoneyError::InvalidQuantity => "invalid_quantity",
            MoneyError::InvalidPrice => "invalid_price",
            MoneyError::InvalidRate => "invalid_rate",
            MoneyError::InvalidDiscount => "invalid_discount",
        };
        AppError::BadRequest {
            code,
            message: error.to_string(),
        }
    }
}
