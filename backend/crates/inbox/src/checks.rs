use kernel::Code;

use crate::fields::DocumentFields;

pub const LINE_SUM: Code = Code::new("inbox_check_line_sum");
pub const TAX_SUM: Code = Code::new("inbox_check_tax_sum");
pub const PAYABLE: Code = Code::new("inbox_check_payable");
pub const IBAN: Code = Code::new("inbox_check_iban");
pub const CURRENCY: Code = Code::new("inbox_check_currency");

pub fn iban_valid(iban: &str) -> bool {
    let bytes = iban.as_bytes();
    let shaped = (15..=34).contains(&bytes.len())
        && bytes[..2].iter().all(u8::is_ascii_uppercase)
        && bytes[2..4].iter().all(u8::is_ascii_digit)
        && bytes[4..]
            .iter()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit());
    if !shaped {
        return false;
    }
    let rotated = bytes[4..].iter().chain(&bytes[..4]);
    let remainder = rotated.fold(0u32, |remainder, &byte| {
        if byte.is_ascii_digit() {
            (remainder * 10 + u32::from(byte - b'0')) % 97
        } else {
            (remainder * 100 + u32::from(byte - b'A' + 10)) % 97
        }
    });
    remainder == 1
}

pub fn currency_valid(currency: &str) -> bool {
    currency.len() == 3 && currency.bytes().all(|byte| byte.is_ascii_uppercase())
}

pub fn line_sum(fields: &DocumentFields) -> Option<i64> {
    fields
        .lines
        .iter()
        .try_fold(0i64, |sum, line| sum.checked_add(line.line_extension_cents))
}

pub fn check(fields: impl Into<DocumentFields>) -> Vec<Code> {
    let fields: DocumentFields = fields.into();
    let mut failures = Vec::new();
    if line_sum(&fields) != Some(fields.line_extension_cents) {
        failures.push(LINE_SUM);
    }
    let taxed = fields.tax_exclusive_cents.checked_add(fields.tax_cents);
    if taxed != Some(fields.tax_inclusive_cents) {
        failures.push(TAX_SUM);
    }
    if fields.payable_cents > fields.tax_inclusive_cents {
        failures.push(PAYABLE);
    }
    if fields
        .payee_iban
        .as_deref()
        .is_some_and(|iban| !iban_valid(iban))
    {
        failures.push(IBAN);
    }
    if !currency_valid(&fields.currency) {
        failures.push(CURRENCY);
    }
    failures
}
