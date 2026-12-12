use kernel::{AppError, FieldError};

pub use kernel::codes::INVALID_DATE;
pub const MIN_YEAR: i32 = 2000;
pub const MAX_YEAR: i32 = 2999;

pub type Date = (i32, u32, u32);

fn digits<T: std::str::FromStr>(text: &str) -> Option<T> {
    if text.bytes().all(|byte| byte.is_ascii_digit()) {
        text.parse().ok()
    } else {
        None
    }
}

fn is_leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

pub fn parse_date(text: &str) -> Option<Date> {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i32 = digits(&text[..4])?;
    let month: u32 = digits(&text[5..7])?;
    let day: u32 = digits(&text[8..])?;
    let valid = (MIN_YEAR..=MAX_YEAR).contains(&year)
        && (1..=12).contains(&month)
        && (1..=days_in_month(year, month)).contains(&day);
    valid.then_some((year, month, day))
}

pub fn invalid_date(field: &str) -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: field.into(),
            code: INVALID_DATE,
            detail: None,
            message: "Date must be a valid YYYY-MM-DD date".into(),
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_dates_are_parsed() {
        let cases = [
            ("2026-12-10", (2026, 12, 10)),
            ("2000-01-01", (2000, 1, 1)),
            ("2999-12-31", (2999, 12, 31)),
            ("2024-02-29", (2024, 2, 29)),
            ("2000-02-29", (2000, 2, 29)),
            ("2026-02-28", (2026, 2, 28)),
            ("2026-01-31", (2026, 1, 31)),
            ("2026-03-31", (2026, 3, 31)),
            ("2026-04-30", (2026, 4, 30)),
            ("2026-06-30", (2026, 6, 30)),
            ("2026-09-30", (2026, 9, 30)),
            ("2026-11-30", (2026, 11, 30)),
            ("2026-10-31", (2026, 10, 31)),
        ];
        for (text, date) in cases {
            assert_eq!(parse_date(text), Some(date), "{text}");
        }
    }

    #[test]
    fn invalid_dates_are_refused() {
        let cases = [
            "2026-02-29",
            "2100-02-29",
            "2026-13-01",
            "2026-00-10",
            "2026-12-00",
            "2026-12-32",
            "2026-04-31",
            "2026-06-31",
            "2026-09-31",
            "2026-11-31",
            "2024-02-30",
            "1999-12-31",
            "3000-01-01",
            "2026-1-10",
            "2026-12-1",
            "2026/12/10",
            "2026-12/10",
            "2026/12-10",
            "20261210xx",
            "2026-12-10 ",
            "+026-12-10",
            "2026-+1-10",
            "2026-12-+1",
            "2026-12-é",
            "",
        ];
        for text in cases {
            assert_eq!(parse_date(text), None, "{text}");
        }
    }

    #[test]
    fn leap_years_follow_the_gregorian_rule() {
        for (year, leap) in [(2024, true), (2000, true), (2100, false), (2026, false)] {
            assert_eq!(is_leap(year), leap, "{year}");
        }
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2100, 2), 28);
    }

    #[test]
    fn invalid_date_is_a_field_error() {
        let error = invalid_date("period_date");
        let expected = AppError::Validation {
            fields: vec![FieldError {
                field: "period_date".into(),
                code: INVALID_DATE,
                detail: None,
                message: "Date must be a valid YYYY-MM-DD date".into(),
            }],
        };
        assert_eq!(error, expected);
        assert_eq!(error.status_code(), 422);
    }
}
