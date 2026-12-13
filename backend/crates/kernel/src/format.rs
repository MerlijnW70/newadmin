use std::str::FromStr;

use crate::{AppError, AppResult, Locale};
use rust_decimal::{Decimal, RoundingStrategy};

pub const MONTHS: [(&str, &str); 12] = [
    ("januari", "January"),
    ("februari", "February"),
    ("maart", "March"),
    ("april", "April"),
    ("mei", "May"),
    ("juni", "June"),
    ("juli", "July"),
    ("augustus", "August"),
    ("september", "September"),
    ("oktober", "October"),
    ("november", "November"),
    ("december", "December"),
];

pub fn inconsistent(detail: &str) -> AppError {
    AppError::Internal(format!("format_inconsistent: {detail}"))
}

pub fn decimal(text: &str) -> AppResult<Decimal> {
    Decimal::from_str(text).map_err(|_| inconsistent(text))
}

fn separators(locale: Locale) -> (char, char) {
    match locale {
        Locale::Nl => ('.', ','),
        Locale::En => (',', '.'),
    }
}

fn grouped(digits: &str, separator: char) -> String {
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(separator);
        }
        out.push(digit);
    }
    out
}

pub fn money_value(value: Decimal, locale: Locale) -> String {
    let rounded = value.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    let mut absolute = rounded.abs();
    absolute.rescale(2);
    let text = absolute.to_string();
    let (whole, cents) = text.split_once('.').unwrap_or((&text, "00"));
    let (thousands, decimal) = separators(locale);
    let sign = if rounded < Decimal::ZERO { "-" } else { "" };
    let space = match locale {
        Locale::Nl => " ",
        Locale::En => "",
    };
    format!(
        "{sign}€{space}{}{decimal}{cents}",
        grouped(whole, thousands)
    )
}

pub fn money(amount: &str, locale: Locale) -> AppResult<String> {
    Ok(money_value(decimal(amount)?, locale))
}

pub fn date(iso: &str, locale: Locale) -> AppResult<String> {
    let mut parts = iso.splitn(3, '-');
    let mut next = || parts.next().and_then(|part| part.parse::<u32>().ok());
    let (year, month, day) = match (next(), next(), next()) {
        (Some(year), Some(month), Some(day)) => (year, month, day),
        _ => return Err(inconsistent(iso)),
    };
    let names = month
        .checked_sub(1)
        .and_then(|index| MONTHS.get(index as usize))
        .filter(|_| (1..=31).contains(&day))
        .ok_or_else(|| inconsistent(iso))?;
    let name = match locale {
        Locale::Nl => names.0,
        Locale::En => names.1,
    };
    Ok(format!("{day} {name} {year}"))
}

pub fn quantity(text: &str, locale: Locale) -> AppResult<String> {
    let shown = decimal(text)?.normalize().to_string();
    let (_, separator) = separators(locale);
    Ok(shown.replace('.', &separator.to_string()))
}

pub fn percent(basis_points: u32, locale: Locale) -> String {
    let (_, separator) = separators(locale);
    let whole = basis_points / 100;
    let rest = basis_points % 100;
    if rest == 0 {
        format!("{whole}%")
    } else if rest.is_multiple_of(10) {
        format!("{whole}{separator}{}%", rest / 10)
    } else {
        format!("{whole}{separator}{rest:02}%")
    }
}

#[cfg(test)]
#[path = "format_tests.rs"]
mod tests;
