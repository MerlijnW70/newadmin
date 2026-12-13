use kernel::Code;
use kernel::date::Date;
use kernel::money::{Cents, Fraction, MAX_AMOUNT_CENTS, Sign};
use kernel::{AppError, AppResult, FieldError};

use crate::model::METHODS;

pub const MAX_REFERENCE_CHARS: usize = 140;
pub const MAX_NOTE_CHARS: usize = 500;
pub const MAX_REASON_CHARS: usize = 200;
pub use kernel::codes::INVALID_AMOUNT;
pub use kernel::codes::INVALID_DATE;
pub const INVALID_METHOD: Code = Code::new("invalid_method");
pub use kernel::codes::INVALID_LENGTH;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidPayment {
    pub cents: i64,
    pub paid_on: Date,
    pub method: String,
    pub reference: Option<String>,
    pub note: Option<String>,
}

fn field(name: &str, code: Code, message: &str) -> FieldError {
    FieldError {
        field: name.into(),
        code,
        detail: None,
        message: message.into(),
    }
}

pub fn parse_cents(text: &str) -> Option<i64> {
    Cents::parse_max(text, Fraction::UpTo2, Sign::Signed, MAX_AMOUNT_CENTS)
        .filter(|cents| *cents != 0)
}

fn optional_text(value: Option<&str>, max: usize) -> Result<Option<String>, ()> {
    let trimmed = value.map(str::trim).unwrap_or_default();
    match trimmed.chars().count() {
        0 => Ok(None),
        count if count <= max => Ok(Some(trimmed.to_string())),
        _ => Err(()),
    }
}

pub fn paid_on(text: &str, today: Date) -> Option<Date> {
    Date::parse(text).filter(|date| *date <= today)
}

pub fn validate_payment(
    amount: &str,
    date: &str,
    method: &str,
    reference: Option<&str>,
    note: Option<&str>,
    today: Date,
) -> AppResult<ValidPayment> {
    let mut errors = Vec::new();
    let cents = parse_cents(amount);
    if cents.is_none() {
        let message =
            "Amount must be a non-zero number with at most 2 decimals, up to 999999999.99";
        errors.push(field("amount", INVALID_AMOUNT, message));
    }
    let paid_on = paid_on(date, today);
    if paid_on.is_none() {
        let message = "Date must be a valid YYYY-MM-DD date from 2000-01-01 up to today";
        errors.push(field("paid_on", INVALID_DATE, message));
    }
    if !METHODS.contains(&method) {
        errors.push(field("method", INVALID_METHOD, "Unknown payment method"));
    }
    let reference = optional_text(reference, MAX_REFERENCE_CHARS).unwrap_or_else(|()| {
        let message = "Reference must be at most 140 characters";
        errors.push(field("reference", INVALID_LENGTH, message));
        None
    });
    let note = optional_text(note, MAX_NOTE_CHARS).unwrap_or_else(|()| {
        errors.push(field(
            "note",
            INVALID_LENGTH,
            "Note must be at most 500 characters",
        ));
        None
    });
    match (cents, paid_on) {
        (Some(cents), Some(paid_on)) if errors.is_empty() => Ok(ValidPayment {
            cents,
            paid_on,
            method: method.into(),
            reference,
            note,
        }),
        _ => Err(AppError::Validation { fields: errors }),
    }
}

pub fn validate_reason(reason: &str) -> AppResult<String> {
    let reason = reason.trim();
    if (1..=MAX_REASON_CHARS).contains(&reason.chars().count()) {
        Ok(reason.to_string())
    } else {
        Err(AppError::Validation {
            fields: vec![field(
                "reason",
                INVALID_LENGTH,
                "Reason must be 1 to 200 characters",
            )],
        })
    }
}
