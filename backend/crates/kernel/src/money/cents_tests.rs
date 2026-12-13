use super::*;

use Fraction::{Exactly2, UpTo2};
use Sign::{Signed, Unsigned};

#[test]
fn exactly_two_decimals() {
    let cases = [
        ("0.00", Some(0)),
        ("225.00", Some(22_500)),
        ("-0.50", Some(-50)),
        ("-1234.05", Some(-123_405)),
        ("1", None),
        ("1.5", None),
        ("1.005", None),
        (".50", None),
        ("1.", None),
        ("a.00", None),
        ("1.0a", None),
        ("--1.00", None),
        ("+1.00", None),
        ("-", None),
        ("", None),
    ];
    for (text, expected) in cases {
        assert_eq!(Cents::parse(text, Exactly2, Signed), expected, "{text}");
    }
    assert_eq!(Cents::parse("-1.00", Exactly2, Unsigned), None);
    assert_eq!(Cents::parse("1.00", Exactly2, Unsigned), Some(100));
}

#[test]
fn up_to_two_decimals() {
    let cases = [
        ("0", Some(0)),
        ("12", Some(1200)),
        ("12.5", Some(1250)),
        ("12.05", Some(1205)),
        ("-3.10", Some(-310)),
        ("007.1", Some(710)),
        ("12.", None),
        ("12.345", None),
        (".5", None),
        ("1,50", None),
        ("+1", None),
        ("1 ", None),
        ("1.-5", None),
    ];
    for (text, expected) in cases {
        assert_eq!(Cents::parse(text, UpTo2, Signed), expected, "{text}");
    }
    assert_eq!(Cents::parse("7", UpTo2, Unsigned), Some(700));
    assert_eq!(Cents::parse("-1", UpTo2, Unsigned), None);
}

#[test]
fn overflow_is_refused() {
    let largest = "92233720368547758.07";
    assert_eq!(Cents::parse(largest, Exactly2, Signed), Some(i64::MAX));
    assert_eq!(
        Cents::parse("-92233720368547758.07", Exactly2, Signed),
        Some(-i64::MAX)
    );
    for text in [
        "92233720368547758.08",
        "92233720368547759",
        "99999999999999999999",
    ] {
        assert_eq!(Cents::parse(text, UpTo2, Signed), None, "{text}");
    }
}

#[test]
fn a_maximum_bounds_both_signs() {
    let parse = |text| Cents::parse_max(text, UpTo2, Signed, 1_000);
    assert_eq!(parse("10"), Some(1_000));
    assert_eq!(parse("-10"), Some(-1_000));
    assert_eq!(parse("10.01"), None);
    assert_eq!(parse("-10.01"), None);
    assert_eq!(parse("x"), None);
    assert_eq!(Cents::parse_max("1.00", Exactly2, Unsigned, 99), None);
}
