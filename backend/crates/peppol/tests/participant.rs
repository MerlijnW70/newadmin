#![cfg(test)]

use kernel::AppError;
use peppol::participant::{
    BE_ENTERPRISE, BE_VAT, IDENTIFIER_INVALID, NL_KVK, NL_OIN, NL_VAT, PREFIX, SCHEME_UNSUPPORTED,
    be_enterprise, qualified,
};
use peppol::{ParticipantError, ParticipantId};

fn with_check(base: u64) -> String {
    format!("{base:08}{:02}", 97 - base % 97)
}

fn refused(scheme: &str, value: &str) -> ParticipantError {
    ParticipantId::new(scheme, value).unwrap_err()
}

#[test]
fn r1_scheme_codes_and_error_codes_are_fixed() {
    assert_eq!(
        [NL_KVK, NL_OIN, NL_VAT, BE_ENTERPRISE, BE_VAT],
        ["0106", "0190", "9944", "0208", "9925"]
    );
    assert_eq!(PREFIX, "iso6523-actorid-upis::");
    assert_eq!(
        [SCHEME_UNSUPPORTED, IDENTIFIER_INVALID],
        ["peppol_scheme_unsupported", "peppol_identifier_invalid"]
    );
    assert_eq!(
        ParticipantError::SchemeUnsupported.code(),
        SCHEME_UNSUPPORTED
    );
    assert_eq!(
        ParticipantError::IdentifierInvalid.code(),
        IDENTIFIER_INVALID
    );
    let unsupported = AppError::from(ParticipantError::SchemeUnsupported);
    let message = "Only the Peppol schemes 0106, 0190, 9944, 0208 and 9925 are supported";
    let expected = AppError::Conflict {
        code: SCHEME_UNSUPPORTED,
        message: message.into(),
    };
    assert_eq!(unsupported, expected);
    let invalid = AppError::from(ParticipantError::IdentifierInvalid);
    let expected = AppError::Conflict {
        code: IDENTIFIER_INVALID,
        message: "The Peppol identifier does not fit its scheme".into(),
    };
    assert_eq!(invalid, expected);
    assert_eq!(invalid.status_code(), 409);
}

#[test]
fn r1_nl_kvk_is_eight_digits() {
    let id = ParticipantId::new(NL_KVK, "12345678").unwrap();
    assert_eq!((id.scheme(), id.value()), ("0106", "12345678"));
    for value in [
        "1234567",
        "123456789",
        "1234567a",
        "+1234567",
        "",
        "１2345678",
    ] {
        assert_eq!(
            refused(NL_KVK, value),
            ParticipantError::IdentifierInvalid,
            "{value}"
        );
    }
}

#[test]
fn r1_nl_oin_is_twenty_digits() {
    let value = "00000001234567890000";
    assert_eq!(ParticipantId::new(NL_OIN, value).unwrap().value(), value);
    for value in [
        "0000000123456789000",
        "000000012345678900000",
        "0000000123456789000x",
    ] {
        assert_eq!(
            refused(NL_OIN, value),
            ParticipantError::IdentifierInvalid,
            "{value}"
        );
    }
}

#[test]
fn r1_nl_vat_is_nl_nine_digits_b_two_digits() {
    let id = ParticipantId::new(NL_VAT, "nl123456789b01").unwrap();
    assert_eq!(id.value(), "NL123456789B01");
    for value in [
        "NL123456789B0",
        "NL123456789B012",
        "NL12345678B01",
        "NL1234567890B01",
        "NL123456789C01",
        "NL12345678XB01",
        "NL123456789B0X",
        "BE123456789B01",
        "123456789B01NL",
        "NLé23456789B01",
        "NL123456789é01",
        "",
    ] {
        assert_eq!(
            refused(NL_VAT, value),
            ParticipantError::IdentifierInvalid,
            "{value}"
        );
    }
}

#[test]
fn r1_be_enterprise_numbers_pass_mod_97() {
    let zero = with_check(1_234_567);
    let one = with_check(14_567_890);
    let two = with_check(21_234_567);
    assert!(zero.starts_with('0') && one.starts_with('1') && two.starts_with('2'));
    for value in [&zero, &one] {
        assert!(be_enterprise(value), "{value}");
        assert_eq!(
            ParticipantId::new(BE_ENTERPRISE, value).unwrap().value(),
            value
        );
    }
    assert!(!be_enterprise(&two));
    let multiple = with_check(97 * 2);
    assert!(multiple.ends_with("97"));
    assert!(be_enterprise(&multiple));
    let mut wrong = zero.clone();
    let last = wrong.pop().unwrap();
    wrong.push(if last == '9' { '0' } else { '9' });
    let short = zero.get(1..).unwrap();
    let long = format!("{zero}0");
    let signed = format!("+{short}");
    for value in [wrong.as_str(), short, &long, &signed, "", "01234567ab"] {
        assert!(!be_enterprise(value), "{value}");
        assert_eq!(
            refused(BE_ENTERPRISE, value),
            ParticipantError::IdentifierInvalid,
            "{value}"
        );
    }
}

#[test]
fn r1_be_vat_is_be_and_a_valid_enterprise_number() {
    let number = with_check(12_345_678);
    let id = ParticipantId::new(BE_VAT, &format!("be{number}")).unwrap();
    assert_eq!(id.value(), format!("BE{number}"));
    let bad = with_check(21_234_567);
    for value in [
        number.clone(),
        format!("NL{number}"),
        format!("BE{bad}"),
        format!("BE{number}1"),
    ] {
        assert_eq!(
            refused(BE_VAT, &value),
            ParticipantError::IdentifierInvalid,
            "{value}"
        );
    }
}

#[test]
fn r1_other_schemes_are_unsupported() {
    for scheme in ["0088", "9930", "106", "", "01060"] {
        let error = refused(scheme, "12345678");
        assert_eq!(error, ParticipantError::SchemeUnsupported, "{scheme}");
    }
}

#[test]
fn r1_both_input_forms_parse_and_display_is_qualified() {
    let plain = ParticipantId::parse("0106:12345678").unwrap();
    let full = ParticipantId::parse("iso6523-actorid-upis::0106:12345678").unwrap();
    assert_eq!(plain, full);
    assert_eq!(full.to_string(), "iso6523-actorid-upis::0106:12345678");
    assert_eq!(qualified("9944", "NL1"), "iso6523-actorid-upis::9944:NL1");
    let lower = ParticipantId::parse("9944:nl123456789b01").unwrap();
    let upper = ParticipantId::parse("9944:NL123456789B01").unwrap();
    assert_eq!(lower, upper);
    assert_eq!(
        lower.to_string(),
        "iso6523-actorid-upis::9944:NL123456789B01"
    );
    let error = |text: &str| ParticipantId::parse(text).unwrap_err();
    assert_eq!(error("012345678"), ParticipantError::IdentifierInvalid);
    assert_eq!(error(""), ParticipantError::IdentifierInvalid);
    assert_eq!(error("0106:1234"), ParticipantError::IdentifierInvalid);
    assert_eq!(error("0088:12345678"), ParticipantError::SchemeUnsupported);
    assert_eq!(
        error("iso6523-actorid-upis:0106:12345678"),
        ParticipantError::SchemeUnsupported
    );
    assert_eq!(
        error("ISO6523-ACTORID-UPIS::0106:12345678"),
        ParticipantError::SchemeUnsupported
    );
}
