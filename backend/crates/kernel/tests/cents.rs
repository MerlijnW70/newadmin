#![cfg(test)]

use kernel::money::{Cents, Fraction, Sign};

#[test]
fn e3_amounts() {
    assert_eq!(
        Cents::parse("-12.50", Fraction::Exactly2, Sign::Signed),
        Some(-1250)
    );
    assert_eq!(Cents::parse("12.5", Fraction::Exactly2, Sign::Signed), None);
    assert_eq!(
        Cents::parse("7", Fraction::UpTo2, Sign::Unsigned),
        Some(700)
    );
    assert_eq!(Cents::parse("-1", Fraction::UpTo2, Sign::Unsigned), None);
    let long = "1".repeat(30);
    for fraction in [Fraction::Exactly2, Fraction::UpTo2] {
        for sign in [Sign::Signed, Sign::Unsigned] {
            assert_eq!(Cents::parse(&long, fraction, sign), None);
            assert_eq!(Cents::parse(&format!("{long}.00"), fraction, sign), None);
        }
    }
}
