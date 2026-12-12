use crate::AppError;
use crate::codes;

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
            MoneyError::CurrencyMismatch => codes::CURRENCY_MISMATCH,
            MoneyError::InvalidQuantity => codes::INVALID_QUANTITY,
            MoneyError::InvalidPrice => codes::INVALID_PRICE,
            MoneyError::InvalidRate => codes::INVALID_RATE,
            MoneyError::InvalidDiscount => codes::INVALID_DISCOUNT,
        };
        AppError::BadRequest {
            code,
            message: error.to_string(),
        }
    }
}
