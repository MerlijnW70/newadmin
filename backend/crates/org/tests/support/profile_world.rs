use org::profile::validate;
use org::{ProfileAddress, ProfileAddressInput, ProfileInput, ValidProfile};

pub fn numeric(text: &str) -> String {
    let digit = |c: char| match c {
        '0'..='9' => c.to_string(),
        _ => (u32::from(c) - u32::from('A') + 10).to_string(),
    };
    text.chars().map(digit).collect()
}

pub fn mod97(digits: &str) -> u64 {
    let mut rest = String::new();
    for chunk in digits.as_bytes().chunks(7) {
        rest.push_str(std::str::from_utf8(chunk).unwrap());
        rest = (rest.parse::<u64>().unwrap() % 97).to_string();
    }
    rest.parse().unwrap()
}

pub fn iban(country: &str, bban: &str) -> String {
    let check = 98 - mod97(&numeric(&format!("{bban}{country}00")));
    format!("{country}{check:02}{bban}")
}

pub fn bad_check(iban: &str) -> String {
    let check: u32 = iban.get(2..4).unwrap().parse().unwrap();
    format!(
        "{}{:02}{}",
        iban.get(..2).unwrap(),
        (check + 1) % 100,
        iban.get(4..).unwrap()
    )
}

pub fn s(value: &str) -> Option<String> {
    Some(value.to_string())
}

pub fn complete() -> ProfileInput {
    let spaced = iban("NL", "ZZZZ0000000001").to_lowercase();
    let spaced = format!("{} {}", spaced.get(..9).unwrap(), spaced.get(9..).unwrap());
    ProfileInput {
        legal_name: s("  Acme Holding BV "),
        address: ProfileAddressInput {
            street: s(" Main 1 "),
            postal_code: s("1234ab"),
            city: s(" Amsterdam "),
            country_code: s("nl"),
        },
        vat_number: s(" nl 1234.56.789.b01 "),
        coc_number: s("1234 5678"),
        iban: s(&spaced),
        bic: s(" zzzz nl 2a "),
        email: s(" Info@Example.NL "),
        phone: s(" +31 20 123 "),
        website: s(" https://example.test "),
    }
}

pub fn normalized() -> ValidProfile {
    ValidProfile {
        legal_name: s("Acme Holding BV"),
        address: ProfileAddress {
            street: s("Main 1"),
            postal_code: s("1234 AB"),
            city: s("Amsterdam"),
            country_code: "NL".into(),
        },
        vat_number: s("NL123456789B01"),
        coc_number: s("12345678"),
        iban: Some(iban("NL", "ZZZZ0000000001")),
        bic: s("ZZZZNL2A"),
        email: s("info@example.nl"),
        phone: s("+31 20 123"),
        website: s("https://example.test"),
    }
}

pub fn empty() -> ValidProfile {
    ValidProfile {
        address: ProfileAddress {
            country_code: "NL".into(),
            ..ProfileAddress::default()
        },
        ..ValidProfile::default()
    }
}

pub fn ok(edit: impl Fn(&mut ProfileInput)) -> ValidProfile {
    let mut input = ProfileInput::default();
    edit(&mut input);
    validate(&input).unwrap()
}
