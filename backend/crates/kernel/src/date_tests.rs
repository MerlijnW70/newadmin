use super::*;

fn ymd(date: Date) -> (i32, u32, u32) {
    (date.year(), date.month(), date.day())
}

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
    for (text, expected) in cases {
        let date = Date::parse(text).unwrap();
        assert_eq!(ymd(date), expected, "{text}");
        assert_eq!(date.to_string(), text);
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
        "202é-12-10",
        "",
    ];
    for text in cases {
        assert_eq!(Date::parse(text), None, "{text}");
    }
}

#[test]
fn leap_years_follow_the_gregorian_rule() {
    for (year, leap) in [(2024, true), (2000, true), (2100, false), (2026, false)] {
        assert_eq!(is_leap(year), leap, "{year}");
    }
    let months = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    for (index, days) in months.into_iter().enumerate() {
        let month = u32::try_from(index + 1).unwrap();
        assert_eq!(days_in_month(2026, month), days, "{month}");
    }
    assert_eq!(days_in_month(2024, 2), 29);
    assert_eq!(days_in_month(2100, 2), 28);
}

#[test]
fn from_ymd_checks_only_the_calendar() {
    assert_eq!(Date::from_ymd(1970, 1, 1).map(ymd), Some((1970, 1, 1)));
    assert_eq!(Date::from_ymd(3000, 12, 31).map(ymd), Some((3000, 12, 31)));
    assert_eq!(Date::from_ymd(2024, 2, 29).map(ymd), Some((2024, 2, 29)));
    for (year, month, day) in [(2026, 2, 29), (2026, 0, 1), (2026, 13, 1), (2026, 1, 0)] {
        assert_eq!(
            Date::from_ymd(year, month, day),
            None,
            "{year}-{month}-{day}"
        );
    }
    assert_eq!(Date::from_ymd(5, 3, 7).unwrap().to_string(), "0005-03-07");
}

#[test]
fn day_numbers_count_days_since_the_epoch() {
    let cases = [
        ((1970, 1, 1), 0),
        ((1970, 3, 1), 59),
        ((1969, 12, 31), -1),
        ((2000, 1, 1), 10_957),
        ((2000, 2, 29), 11_016),
        ((2000, 3, 1), 11_017),
        ((2024, 12, 31), 20_088),
        ((2026, 1, 31), 20_484),
        ((2026, 3, 2), 20_514),
        ((2026, 12, 1), 20_788),
        ((2026, 12, 31), 20_818),
    ];
    for ((year, month, day), days) in cases {
        let date = Date::from_ymd(year, month, day).unwrap();
        assert_eq!(date.day_number(), days, "{date}");
        assert_eq!(Date::from_day_number(days), Some(date), "{days}");
    }
}

#[test]
fn every_day_round_trips_through_its_number() {
    let mut date = Date::from_ymd(1999, 12, 1).unwrap();
    let mut expected = date.day_number();
    while date.year() < 2101 {
        assert_eq!(date.day_number(), expected, "{date}");
        assert_eq!(Date::from_day_number(expected), Some(date), "{date}");
        let next = if date.day() < days_in_month(date.year(), date.month()) {
            Date::from_ymd(date.year(), date.month(), date.day() + 1)
        } else if date.month() < 12 {
            Date::from_ymd(date.year(), date.month() + 1, 1)
        } else {
            Date::from_ymd(date.year() + 1, 1, 1)
        };
        date = next.unwrap();
        expected += 1;
    }
    assert_eq!(Date::from_day_number(i64::MAX), None);
    assert_eq!(Date::from_day_number(i64::MAX - 719_468), None);
}

#[test]
fn days_are_added_and_counted() {
    let first = Date::parse("2026-03-01").unwrap();
    assert_eq!(first.add_days(-1).unwrap().to_string(), "2026-02-28");
    assert_eq!(first.add_days(0), Some(first));
    assert_eq!(first.add_days(31).unwrap().to_string(), "2026-04-01");
    assert_eq!(first.add_days(i64::MAX), None);
    let later = Date::parse("2027-03-01").unwrap();
    assert_eq!(first.days_until(later), 365);
    assert_eq!(later.days_until(first), -365);
    assert!(first < later);
    assert!(Date::parse("2026-02-28").unwrap() < first);
    assert!(Date::parse("2026-02-02").unwrap() > Date::parse("2026-01-31").unwrap());
}

#[test]
fn constants_are_fixed() {
    assert_eq!(BUSINESS_TZ, "Europe/Amsterdam");
    assert_eq!((MIN_YEAR, MAX_YEAR), (2000, 2999));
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
