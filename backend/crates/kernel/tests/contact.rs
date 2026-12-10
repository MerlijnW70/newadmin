#![cfg(test)]

use kernel::contact::{
    DEFAULT_COUNTRY, MAX_COC_CHARS, MAX_PHONE_CHARS, MAX_POSTAL_CODE_CHARS, VAT_SEPARATORS,
    normalize_coc_number, normalize_country, normalize_phone, normalize_postal_code,
    normalize_vat_number,
};

fn some(value: &str) -> Option<String> {
    Some(value.to_string())
}

#[test]
fn constants_keep_the_client_limits() {
    assert_eq!(DEFAULT_COUNTRY, "NL");
    assert_eq!(MAX_PHONE_CHARS, 40);
    assert_eq!(MAX_POSTAL_CODE_CHARS, 20);
    assert_eq!(MAX_COC_CHARS, 20);
    assert_eq!(VAT_SEPARATORS, [' ', '.', '-']);
}

#[test]
fn e1_vat_numbers_are_cleaned_and_checked() {
    assert_eq!(
        normalize_vat_number(" nl 1234.56.789.b01 "),
        some("NL123456789B01")
    );
    for (raw, clean) in [
        ("de-123456789", "DE123456789"),
        ("BE12", "BE12"),
        ("FR123456789012A", "FR123456789012A"),
        ("nl000000000b99", "NL000000000B99"),
    ] {
        assert_eq!(normalize_vat_number(raw), some(clean), "{raw}");
    }
    let bad = "NL123 NL123456789A01 NL12345678XB01 NL123456789B0X NL123456789B012 \
               DE1 FR1234567890123A 1E123456 D1123456 DE12345_6 ÄB123456 .-";
    for bad in bad.split(' ') {
        assert_eq!(normalize_vat_number(bad), None, "{bad}");
    }
}

#[test]
fn coc_numbers_depend_on_the_country() {
    assert_eq!(normalize_coc_number("1234 5678", true), some("12345678"));
    for bad in ["123", "123456789", "1234567A"] {
        assert_eq!(normalize_coc_number(bad, true), None, "{bad}");
    }
    let longest = "a1".repeat(10);
    for (raw, clean) in [("1", "1"), ("HRB 1234", "HRB1234"), (&longest, &longest)] {
        assert_eq!(normalize_coc_number(raw, false), some(clean), "{raw}");
    }
    for bad in [format!("{longest}1"), "12-34".into(), "1é".into()] {
        assert_eq!(normalize_coc_number(&bad, false), None, "{bad}");
    }
}

#[test]
fn e1_postal_codes_depend_on_the_country() {
    assert_eq!(normalize_postal_code("1234ab", true), some("1234 AB"));
    for raw in ["1234 ab", "1234AB", "12 34 AB"] {
        assert_eq!(normalize_postal_code(raw, true), some("1234 AB"), "{raw}");
    }
    for bad in ["1234", "1234abc", "123ab", "12345ab", "a234ab", "1234a1"] {
        assert_eq!(normalize_postal_code(bad, true), None, "{bad}");
    }
    let longest = "p".repeat(20);
    for (raw, clean) in [
        ("10115", "10115"),
        ("1234ab", "1234ab"),
        (&longest, &longest),
    ] {
        assert_eq!(normalize_postal_code(raw, false), some(clean), "{raw}");
    }
    let wide = "é".repeat(20);
    assert_eq!(normalize_postal_code(&wide, false), Some(wide.clone()));
    assert_eq!(normalize_postal_code(&"p".repeat(21), false), None);
}

#[test]
fn phones_allow_digits_and_a_few_symbols() {
    assert_eq!(
        normalize_phone("+31 (0)20-123.45"),
        some("+31 (0)20-123.45")
    );
    let longest = "1".repeat(40);
    assert_eq!(normalize_phone(&longest), Some(longest.clone()));
    for bad in [&"1".repeat(41), "12a", "1/2", "+31_20"] {
        assert_eq!(normalize_phone(bad), None, "{bad}");
    }
}

#[test]
fn countries_default_to_nl_and_are_uppercased() {
    assert_eq!(normalize_country(None), some("NL"));
    assert_eq!(normalize_country(Some("be")), some("BE"));
    assert_eq!(normalize_country(Some("DE")), some("DE"));
    for bad in ["", "N", "NLD", "N1", " NL", "ÄB"] {
        assert_eq!(normalize_country(Some(bad)), None, "{bad}");
    }
}
