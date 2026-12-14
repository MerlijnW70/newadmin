use kernel::Code;
use kernel::codes::{
    INVALID_COC_NUMBER, INVALID_COUNTRY, INVALID_EMAIL, INVALID_KIND, INVALID_LENGTH,
    INVALID_LOCALE, INVALID_PHONE, INVALID_POSTAL_CODE, INVALID_RANGE, INVALID_VAT_NUMBER,
};
use kernel::contact::{
    VAT_SEPARATORS, normalize_coc_number, normalize_country, normalize_phone,
    normalize_postal_code, normalize_vat_number,
};
use kernel::email::normalize_email;
use kernel::{AppError, AppResult, FieldError, Locale};

use crate::model::{ClientInput, ValidAddress, ValidClient};

pub use kernel::contact::{DEFAULT_COUNTRY, MAX_COC_CHARS, MAX_PHONE_CHARS, MAX_POSTAL_CODE_CHARS};

pub const KINDS: [&str; 2] = ["company", "person"];
pub const MAX_NAME_CHARS: usize = 200;
pub const MAX_STREET_CHARS: usize = 200;
pub const MAX_CITY_CHARS: usize = 100;
pub const MAX_NOTES_CHARS: usize = 2000;
pub const DEFAULT_PAYMENT_TERM_DAYS: i32 = 30;
pub const MAX_PAYMENT_TERM_DAYS: i32 = 365;

pub(crate) type Spec = (&'static str, Code, &'static str);

const KIND: Spec = ("kind", INVALID_KIND, "Kind must be company or person");
pub(crate) const NAME: Spec = ("name", INVALID_LENGTH, "Name must be 1 to 200 characters");
pub(crate) const EMAIL: Spec = ("email", INVALID_EMAIL, "Email address is invalid");
pub(crate) const PHONE: Spec = ("phone", INVALID_PHONE, "Phone number is invalid");
const VAT: Spec = ("vat_number", INVALID_VAT_NUMBER, "VAT number is invalid");
const COC: Spec = ("coc_number", INVALID_COC_NUMBER, "KvK number is invalid");
const STREET: Spec = ("address.street", INVALID_LENGTH, "Street is too long");
const POSTAL: Spec = (
    "address.postal_code",
    INVALID_POSTAL_CODE,
    "Postal code is invalid",
);
const CITY: Spec = ("address.city", INVALID_LENGTH, "City is too long");
const COUNTRY: Spec = (
    "address.country_code",
    INVALID_COUNTRY,
    "Country is invalid",
);
const TERM: Spec = (
    "payment_term_days",
    INVALID_RANGE,
    "Payment term must be 0 to 365 days",
);
const NOTES: Spec = ("notes", INVALID_LENGTH, "Notes are too long");
const LOCALE: Spec = (
    "document_locale",
    INVALID_LOCALE,
    "Language must be nl or en",
);

pub(crate) struct Errors(pub(crate) Vec<FieldError>);

impl Errors {
    pub(crate) fn take<T: Default>(&mut self, (field, code, message): Spec, value: Option<T>) -> T {
        match value {
            Some(value) => value,
            None => {
                self.0.push(FieldError::new(field, code, message));
                T::default()
            }
        }
    }

    pub(crate) fn finish<T>(self, valid: T) -> AppResult<T> {
        if self.0.is_empty() {
            Ok(valid)
        } else {
            Err(AppError::Validation { fields: self.0 })
        }
    }
}

pub(crate) fn optional(
    value: Option<&str>,
    clean: impl Fn(&str) -> String,
    check: impl Fn(String) -> Option<String>,
) -> Option<Option<String>> {
    match value.map(clean).filter(|value| !value.is_empty()) {
        None => Some(None),
        Some(value) => check(value).map(Some),
    }
}

pub(crate) fn trimmed(value: &str) -> String {
    value.trim().to_string()
}

fn at_most(max: usize) -> impl Fn(String) -> Option<String> {
    move |value| (value.chars().count() <= max).then_some(value)
}

pub(crate) fn text(value: Option<&str>, max: usize) -> Option<Option<String>> {
    optional(value, trimmed, at_most(max))
}

pub(crate) fn name(value: &str) -> Option<String> {
    let value = value.trim();
    let length = value.chars().count();
    (1..=MAX_NAME_CHARS)
        .contains(&length)
        .then(|| value.to_string())
}

fn kind(value: &str) -> Option<String> {
    KINDS.contains(&value).then(|| value.to_string())
}

fn without_separators(value: &str) -> String {
    value.trim_matches(VAT_SEPARATORS).to_string()
}

fn without_outer_spaces(value: &str) -> String {
    value.trim_matches(' ').to_string()
}

fn payment_term(value: Option<i32>) -> Option<i32> {
    let value = value.unwrap_or(DEFAULT_PAYMENT_TERM_DAYS);
    (0..=MAX_PAYMENT_TERM_DAYS)
        .contains(&value)
        .then_some(value)
}

fn document_locale(value: Option<&str>) -> Option<Option<Locale>> {
    value.map_or(Some(None), |value| value.parse().ok().map(Some))
}

pub fn validate(input: &ClientInput) -> AppResult<ValidClient> {
    let mut errors = Errors(Vec::new());
    let address = &input.address;
    let country_code = normalize_country(address.country_code.as_deref());
    let dutch = country_code.as_deref() == Some(DEFAULT_COUNTRY);
    let email = optional(input.email.as_deref(), trimmed, |v| normalize_email(&v));
    let valid = ValidClient {
        kind: errors.take(KIND, kind(&input.kind)),
        name: errors.take(NAME, name(&input.name)),
        email: errors.take(EMAIL, email),
        phone: errors.take(
            PHONE,
            optional(input.phone.as_deref(), trimmed, |v| normalize_phone(&v)),
        ),
        vat_number: errors.take(
            VAT,
            optional(input.vat_number.as_deref(), without_separators, |v| {
                normalize_vat_number(&v)
            }),
        ),
        coc_number: errors.take(
            COC,
            optional(input.coc_number.as_deref(), without_outer_spaces, |v| {
                normalize_coc_number(&v, dutch)
            }),
        ),
        address: ValidAddress {
            street: errors.take(STREET, text(address.street.as_deref(), MAX_STREET_CHARS)),
            postal_code: errors.take(
                POSTAL,
                optional(address.postal_code.as_deref(), trimmed, |v| {
                    normalize_postal_code(&v, dutch)
                }),
            ),
            city: errors.take(CITY, text(address.city.as_deref(), MAX_CITY_CHARS)),
            country_code: errors.take(COUNTRY, country_code),
        },
        payment_term_days: errors.take(TERM, payment_term(input.payment_term_days)),
        notes: errors.take(NOTES, text(input.notes.as_deref(), MAX_NOTES_CHARS)),
        document_locale: errors.take(LOCALE, document_locale(input.document_locale.as_deref())),
    };
    errors.finish(valid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AddressInput;

    type Setter = fn(&mut ClientInput, Option<String>);

    fn s(value: &str) -> Option<String> {
        Some(value.to_string())
    }

    fn with(edit: impl Fn(&mut ClientInput)) -> ClientInput {
        let mut input = ClientInput {
            kind: "company".into(),
            name: "Acme".into(),
            email: None,
            phone: None,
            vat_number: None,
            coc_number: None,
            address: AddressInput::default(),
            payment_term_days: None,
            notes: None,
            document_locale: None,
        };
        edit(&mut input);
        input
    }

    fn ok(edit: impl Fn(&mut ClientInput)) -> ValidClient {
        validate(&with(edit)).unwrap()
    }

    fn fails(edit: impl Fn(&mut ClientInput), spec: Spec) {
        let Err(AppError::Validation { fields }) = validate(&with(edit)) else {
            panic!("{spec:?} must fail")
        };
        let found: Vec<_> = fields.iter().map(|f| (f.field.as_str(), f.code)).collect();
        assert_eq!(found, [(spec.0, spec.1)]);
        assert_eq!(fields[0].message, spec.2);
    }

    #[test]
    fn minimal_input_gets_the_defaults() {
        let expected = ValidClient {
            kind: "company".into(),
            name: "Acme".into(),
            address: ValidAddress {
                country_code: "NL".into(),
                ..ValidAddress::default()
            },
            payment_term_days: 30,
            ..ValidClient::default()
        };
        assert_eq!(ok(|_| {}), expected);
    }

    #[test]
    fn full_input_is_normalized() {
        let input = ClientInput {
            kind: "person".into(),
            name: "  Ann  ".into(),
            email: s(" Info@Example.NL "),
            phone: s(" +31 (0)20-123.45 "),
            vat_number: s(" nl 1234.56.789.b01 "),
            coc_number: s("1234 5678"),
            address: AddressInput {
                street: s(" Main 1 "),
                postal_code: s(" 1234ab "),
                city: s(" Amsterdam "),
                country_code: s("nl"),
            },
            payment_term_days: Some(0),
            notes: s(" note "),
            document_locale: s("en"),
        };
        let expected = ValidClient {
            kind: "person".into(),
            name: "Ann".into(),
            email: s("info@example.nl"),
            phone: s("+31 (0)20-123.45"),
            vat_number: s("NL123456789B01"),
            coc_number: s("12345678"),
            address: ValidAddress {
                street: s("Main 1"),
                postal_code: s("1234 AB"),
                city: s("Amsterdam"),
                country_code: "NL".into(),
            },
            payment_term_days: 0,
            notes: s("note"),
            document_locale: Some(Locale::En),
        };
        assert_eq!(validate(&input), Ok(expected));
    }

    #[test]
    fn blank_optional_fields_become_none() {
        let valid = ok(|i| {
            i.email = s("  ");
            i.phone = s(" ");
            i.vat_number = s(" .- ");
            i.coc_number = s("   ");
            i.address.street = s(" ");
            i.address.postal_code = s("  ");
            i.address.city = s("");
            i.notes = s(" ");
        });
        assert_eq!(valid, ok(|_| {}));
    }

    #[test]
    fn names_and_kinds_are_checked() {
        let long = "n".repeat(200);
        assert_eq!(ok(|i| i.name = format!(" {long} ")).name, long);
        let wide = "é".repeat(200);
        assert_eq!(ok(|i| i.name = wide.clone()).name, wide);
        assert_eq!(ok(|i| i.name = "A".into()).name, "A");
        for bad in ["", "   ", &"n".repeat(201)] {
            fails(|i| i.name = bad.into(), NAME);
        }
        assert_eq!(ok(|i| i.kind = "person".into()).kind, "person");
        for bad in ["", "Company", " company", "other"] {
            fails(|i| i.kind = bad.into(), KIND);
        }
    }

    #[test]
    fn emails_and_phones_are_checked() {
        for bad in ["x", "@b.nl", "a@"] {
            fails(|i| i.email = s(bad), EMAIL);
        }
        let longest = "1".repeat(40);
        assert_eq!(ok(|i| i.phone = s(&longest)).phone, Some(longest.clone()));
        for bad in [&"1".repeat(41), "12a", "1/2", "+31_20"] {
            fails(|i| i.phone = s(bad), PHONE);
        }
    }

    #[test]
    fn vat_numbers_follow_the_general_and_dutch_patterns() {
        for (raw, clean) in [
            ("de-123456789", "DE123456789"),
            ("BE12", "BE12"),
            ("FR123456789012A", "FR123456789012A"),
            ("nl000000000b99", "NL000000000B99"),
        ] {
            assert_eq!(ok(|i| i.vat_number = s(raw)).vat_number, s(clean), "{raw}");
        }
        let bad = "NL123 NL123456789A01 NL12345678XB01 NL123456789B0X NL123456789B012 \
                   DE1 FR1234567890123A 1E123456 D1123456 DE12345_6 ÄB123456";
        for bad in bad.split(' ') {
            fails(|i| i.vat_number = s(bad), VAT);
        }
    }

    #[test]
    fn coc_numbers_depend_on_the_country() {
        assert_eq!(
            ok(|i| i.coc_number = s(" 1234 5678 ")).coc_number,
            s("12345678")
        );
        for bad in ["123", "123456789", "1234567A"] {
            fails(|i| i.coc_number = s(bad), COC);
        }
        let longest = "a1".repeat(10);
        for (raw, clean) in [("1", "1"), ("HRB 1234", "HRB1234"), (&longest, &longest)] {
            let valid = ok(|i| {
                i.coc_number = s(raw);
                i.address.country_code = s("de");
            });
            assert_eq!(valid.coc_number, s(clean));
        }
        for bad in [format!("{longest}1"), "12-34".into()] {
            let edit = |i: &mut ClientInput| {
                i.coc_number = s(&bad);
                i.address.country_code = s("DE");
            };
            fails(edit, COC);
        }
    }

    #[test]
    fn postal_codes_depend_on_the_country() {
        for raw in ["1234ab", "1234 ab", " 1234AB ", "12 34 AB"] {
            let valid = ok(|i| i.address.postal_code = s(raw));
            assert_eq!(valid.address.postal_code, s("1234 AB"), "{raw}");
        }
        for bad in ["1234", "1234abc", "123ab", "12345ab", "a234ab", "1234a1"] {
            fails(|i| i.address.postal_code = s(bad), POSTAL);
        }
        let longest = "p".repeat(20);
        for (raw, clean) in [(" 10115 ", "10115"), (&longest, &longest)] {
            let valid = ok(|i| {
                i.address.postal_code = s(raw);
                i.address.country_code = s("DE");
            });
            assert_eq!(valid.address.postal_code, s(clean));
        }
        let edit = |i: &mut ClientInput| {
            i.address.postal_code = s(&"p".repeat(21));
            i.address.country_code = s("DE");
        };
        fails(edit, POSTAL);
    }

    #[test]
    fn countries_and_payment_terms_are_checked() {
        let valid = ok(|i| i.address.country_code = s("be"));
        assert_eq!(valid.address.country_code, "BE");
        for bad in ["", "N", "NLD", "N1", " NL", "ÄB"] {
            fails(|i| i.address.country_code = s(bad), COUNTRY);
        }
        for days in [0, 1, 364, 365] {
            assert_eq!(
                ok(|i| i.payment_term_days = Some(days)).payment_term_days,
                days
            );
        }
        for bad in [-1, 366, i32::MIN, i32::MAX] {
            fails(|i| i.payment_term_days = Some(bad), TERM);
        }
    }

    #[test]
    fn street_city_and_notes_are_trimmed_and_limited() {
        let cases: [(Spec, usize, Setter); 3] = [
            (STREET, 200, |i, v| i.address.street = v),
            (CITY, 100, |i, v| i.address.city = v),
            (NOTES, 2000, |i, v| i.notes = v),
        ];
        for (spec, max, set) in cases {
            let longest = "x".repeat(max);
            let valid = ok(|i| set(i, s(&format!(" {longest} "))));
            let stored = [valid.address.street, valid.address.city, valid.notes];
            assert!(stored.contains(&Some(longest.clone())), "{spec:?}");
            fails(|i| set(i, s(&"x".repeat(max + 1))), spec);
        }
    }

    #[test]
    fn every_field_error_is_collected_in_order() {
        let input = ClientInput {
            kind: "x".into(),
            name: "".into(),
            email: s("x"),
            phone: s("x"),
            vat_number: s("NL123"),
            coc_number: s("12-3"),
            address: AddressInput {
                street: s(&"x".repeat(201)),
                postal_code: s(&"p".repeat(21)),
                city: s(&"x".repeat(101)),
                country_code: s("NLD"),
            },
            payment_term_days: Some(400),
            notes: s(&"x".repeat(2001)),
            document_locale: s("fr"),
        };
        let Err(AppError::Validation { fields }) = validate(&input) else {
            panic!()
        };
        let found: Vec<_> = fields.iter().map(|f| (f.field.as_str(), f.code)).collect();
        let specs = [KIND, NAME, EMAIL, PHONE, VAT, COC, STREET, POSTAL, CITY];
        let specs = specs.into_iter().chain([COUNTRY, TERM, NOTES, LOCALE]);
        let expected: Vec<_> = specs.map(|(f, c, _)| (f, c)).collect();
        assert_eq!(found, expected);
        let codes = "invalid_kind invalid_length invalid_email invalid_phone invalid_vat_number \
             invalid_coc_number invalid_length invalid_postal_code invalid_length invalid_country \
             invalid_range invalid_length invalid_locale";
        let codes: Vec<&str> = codes.split_whitespace().collect();
        assert_eq!(found.iter().map(|(_, c)| *c).collect::<Vec<_>>(), codes);
    }
}
