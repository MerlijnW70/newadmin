#![cfg(test)]

use kernel::AppError;
use kernel::Code;
use kernel::codes::{
    INVALID_COC_NUMBER, INVALID_EMAIL, INVALID_LENGTH, INVALID_PHONE, INVALID_VAT_NUMBER,
};
use org::codes::{INVALID_BIC, INVALID_IBAN, INVALID_URL};
use org::profile::{MAX_WEBSITE_CHARS, WEBSITE_SCHEMES, validate};
use org::{ProfileAddressInput, ProfileInput};
use profile_world::{bad_check, complete, empty, iban, normalized, ok, s};

#[path = "support/profile_world.rs"]
pub mod profile_world;

type Setter = fn(&mut ProfileInput, Option<String>);

fn codes(edit: impl Fn(&mut ProfileInput)) -> Vec<(String, &'static str)> {
    let mut input = ProfileInput::default();
    edit(&mut input);
    let Err(AppError::Validation { fields }) = validate(&input) else {
        panic!("{input:?} must fail")
    };
    fields
        .into_iter()
        .map(|f| (f.field, f.code.as_str()))
        .collect()
}

fn rejects(field: &str, code: Code, edit: impl Fn(&mut ProfileInput)) {
    assert_eq!(codes(edit), [(field.to_string(), code.as_str())]);
}

#[test]
fn blank_fields_become_none() {
    assert_eq!(validate(&complete()), Ok(normalized()));
    let blank = ok(|p| {
        p.legal_name = s("  ");
        p.address.street = s(" ");
        p.address.postal_code = s(" ");
        p.address.city = s("");
        p.vat_number = s(" .- ");
        p.coc_number = s("  ");
        p.iban = s(" ");
        p.bic = s("  ");
        p.email = s(" ");
        p.phone = s(" ");
        p.website = s("  ");
    });
    assert_eq!(blank, empty());
    assert_eq!(validate(&ProfileInput::default()), Ok(empty()));
}

#[test]
fn text_fields_are_trimmed_and_limited() {
    let cases: [(&str, usize, Setter); 3] = [
        ("legal_name", 200, |p, v| p.legal_name = v),
        ("address.street", 200, |p, v| p.address.street = v),
        ("address.city", 100, |p, v| p.address.city = v),
    ];
    for (field, max, set) in cases {
        let longest = "é".repeat(max);
        let valid = ok(|p| set(p, Some(format!(" {longest} "))));
        let stored = [valid.legal_name, valid.address.street, valid.address.city];
        assert!(stored.contains(&Some(longest.clone())), "{field}");
        rejects(field, INVALID_LENGTH, |p| set(p, Some("x".repeat(max + 1))));
    }
}

#[test]
fn country_decides_the_postal_code_and_coc_rules() {
    let dutch = ok(|p| p.address.postal_code = s(" 1234ab "));
    assert_eq!(dutch.address.postal_code, s("1234 AB"));
    let code = kernel::codes::INVALID_POSTAL_CODE;
    rejects("address.postal_code", code, |p| {
        p.address.postal_code = s("10115")
    });
    let german = ok(|p| {
        p.address.postal_code = s(" 10115 ");
        p.coc_number = s("HRB 1234");
        p.address.country_code = s("de");
    });
    assert_eq!(german.address.postal_code, s("10115"));
    assert_eq!(german.coc_number, s("HRB1234"));
    assert_eq!(german.address.country_code, "DE");
    rejects("coc_number", INVALID_COC_NUMBER, |p| {
        p.coc_number = s("HRB 1234")
    });
    let code = kernel::codes::INVALID_COUNTRY;
    rejects("address.country_code", code, |p| {
        p.address.country_code = s("NLD")
    });
}

#[test]
fn bank_details_are_normalized_and_checked() {
    let nl = iban("NL", "ZZZZ0000000001");
    let lower = format!(" {} ", nl.to_lowercase());
    assert_eq!(ok(|p| p.iban = s(&lower)).iban, Some(nl.clone()));
    let dollar = format!("{}$", nl.get(..17).unwrap());
    for bad in [bad_check(&nl), nl.get(..17).unwrap().to_string(), dollar] {
        rejects("iban", INVALID_IBAN, |p| p.iban = s(&bad));
    }
    for (raw, clean) in [(" zzzz nl 2a ", "ZZZZNL2A"), ("ZZZZNL2A123", "ZZZZNL2A123")] {
        assert_eq!(ok(|p| p.bic = s(raw)).bic, s(clean), "{raw}");
    }
    let bad = "ABC ZZZZNL2 ZZZZNL2A1 ZZZZNL2A12 ZZZZNL2A1234 ZZZZNL2$ ZZZZNLÄA";
    for bad in bad.split(' ') {
        rejects("bic", INVALID_BIC, |p| p.bic = s(bad));
    }
}

#[test]
fn contact_fields_reuse_the_client_rules() {
    let valid = ok(|p| {
        p.email = s(" A@B.NL ");
        p.phone = s(" 020-123 ");
        p.vat_number = s("de-123456789");
    });
    assert_eq!(valid.email, s("a@b.nl"));
    assert_eq!(valid.phone, s("020-123"));
    assert_eq!(valid.vat_number, s("DE123456789"));
    rejects("email", INVALID_EMAIL, |p| p.email = s("x"));
    rejects("phone", INVALID_PHONE, |p| p.phone = s("12a"));
    rejects("vat_number", INVALID_VAT_NUMBER, |p| {
        p.vat_number = s("NL123")
    });
}

#[test]
fn websites_need_an_http_scheme_and_at_most_two_hundred_characters() {
    assert_eq!(WEBSITE_SCHEMES, ["https://", "http://"]);
    assert_eq!(MAX_WEBSITE_CHARS, 200);
    let longest = format!("https://{}", "w".repeat(192));
    let cases = [(" http://x ", "http://x"), ("https://x", "https://x")];
    for (raw, clean) in cases
        .into_iter()
        .chain([(longest.as_str(), longest.as_str())])
    {
        assert_eq!(ok(|p| p.website = s(raw)).website, s(clean), "{raw}");
    }
    let too_long = format!("{longest}w");
    for bad in ["ftp://x", "example.test", "HTTPS://x", "http:/x", &too_long] {
        rejects("website", INVALID_URL, |p| p.website = s(bad));
    }
}

#[test]
fn every_failing_field_is_collected_in_order() {
    let input = ProfileInput {
        legal_name: s(&"x".repeat(201)),
        address: ProfileAddressInput {
            street: s(&"x".repeat(201)),
            postal_code: s("1"),
            city: s(&"x".repeat(101)),
            country_code: s("N"),
        },
        vat_number: s("X"),
        coc_number: s("1-2"),
        iban: s("NL00"),
        bic: s("X"),
        email: s("x"),
        phone: s("x"),
        website: s("x"),
    };
    let Err(AppError::Validation { fields }) = validate(&input) else {
        panic!()
    };
    let expected = [
        (
            "legal_name",
            "invalid_length",
            "Legal name must be 1 to 200 characters",
        ),
        ("address.street", "invalid_length", "Street is too long"),
        ("address.city", "invalid_length", "City is too long"),
        (
            "address.country_code",
            "invalid_country",
            "Country is invalid",
        ),
        ("vat_number", "invalid_vat_number", "VAT number is invalid"),
        ("coc_number", "invalid_coc_number", "KvK number is invalid"),
        ("iban", "invalid_iban", "IBAN is invalid"),
        ("bic", "invalid_bic", "BIC is invalid"),
        ("email", "invalid_email", "Email address is invalid"),
        ("phone", "invalid_phone", "Phone number is invalid"),
        (
            "website",
            "invalid_url",
            "Website must be an http or https address",
        ),
    ];
    let found: Vec<(&str, &str, &str)> = fields
        .iter()
        .map(|f| (f.field.as_str(), f.code.as_str(), f.message.as_str()))
        .collect();
    assert_eq!(found, expected);
}
