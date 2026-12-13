#![cfg(test)]

use kernel::date::Date;

fn date(text: &str) -> Date {
    Date::parse(text).unwrap()
}

#[test]
fn e1_calendar() {
    assert_eq!(date("2024-02-29").to_string(), "2024-02-29");
    for text in ["2026-02-29", "2026-02-31", "1999-12-31", "3000-01-01"] {
        assert_eq!(Date::parse(text), None, "{text}");
    }
    assert_eq!(Date::from_ymd(1970, 1, 1).unwrap().day_number(), 0);
    assert_eq!(date("2000-03-01").day_number(), 11_017);
    assert_eq!(date("2026-03-01").add_days(-1), Some(date("2026-02-28")));
    assert_eq!(date("2026-02-28").days_until(date("2026-03-01")), 1);
}

#[test]
fn e2_the_calendar_refuses_the_thirty_first_of_february() {
    assert_eq!(Date::parse("2026-02-31"), None);
    assert_eq!(Date::from_ymd(2026, 2, 31), None);
}
