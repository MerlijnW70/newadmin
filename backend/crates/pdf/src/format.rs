use kernel::format::decimal;
use kernel::{AppError, AppResult, Locale};
use rust_decimal::{Decimal, RoundingStrategy};

pub const PRICE_MIN: u32 = 2;
pub const PRICE_MAX: u32 = 4;
pub const THOUSANDS: usize = 3;
pub const IBAN_GROUP: usize = 4;

pub fn inconsistent(detail: &str) -> AppError {
    AppError::Internal(format!("pdf_inconsistent: {detail}"))
}

fn separators(locale: Locale) -> (char, char) {
    match locale {
        Locale::Nl => ('.', ','),
        Locale::En => (',', '.'),
    }
}

pub fn grouped(digits: &str, separator: char) -> String {
    let mut out = String::new();
    let count = digits.chars().count();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (count - index).is_multiple_of(THOUSANDS) {
            out.push(separator);
        }
        out.push(digit);
    }
    out
}

pub fn number(value: Decimal, min: u32, locale: Locale) -> String {
    let mut absolute = value.abs().normalize();
    if absolute.scale() < min {
        absolute.rescale(min);
    }
    let text = absolute.to_string();
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let (thousands, point) = separators(locale);
    let sign = if value < Decimal::ZERO { "-" } else { "" };
    let mut out = format!("{sign}{}", grouped(whole, thousands));
    if !fraction.is_empty() {
        out.push(point);
        out.push_str(fraction);
    }
    out
}

pub fn quantity(text: &str, locale: Locale) -> AppResult<String> {
    Ok(number(decimal(text)?, 0, locale))
}

pub fn price(text: &str, locale: Locale) -> AppResult<String> {
    let strategy = RoundingStrategy::MidpointAwayFromZero;
    let value = decimal(text)?.round_dp_with_strategy(PRICE_MAX, strategy);
    let shown = number(value, PRICE_MIN, locale);
    let (sign, digits) = match shown.strip_prefix('-') {
        Some(digits) => ("-", digits),
        None => ("", shown.as_str()),
    };
    let space = match locale {
        Locale::Nl => " ",
        Locale::En => "",
    };
    Ok(format!("{sign}€{space}{digits}"))
}

pub fn iban(text: &str) -> String {
    let compact: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    let groups: Vec<String> = compact
        .chunks(IBAN_GROUP)
        .map(|group| group.iter().collect())
        .collect();
    groups.join(" ")
}
