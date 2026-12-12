use kernel::Code;
use kernel::codes::INVALID_LOCALE;
use serde_json::json;
use sqlx::types::Uuid;

use super::*;
use crate::codes::UNKNOWN_CLIENT;
use crate::unit::INVALID_UNIT;

type Found = Vec<(String, Code)>;

const EN: ClientInfo = ClientInfo {
    archived: false,
    document_locale: Locale::En,
};
const NL: ClientInfo = ClientInfo {
    archived: false,
    document_locale: Locale::Nl,
};
const ARCHIVED: ClientInfo = ClientInfo {
    archived: true,
    document_locale: Locale::En,
};

fn s(value: &str) -> Option<String> {
    Some(value.to_string())
}

fn vat(category: &str, basis_points: u32) -> LineVat {
    let category = category.into();
    LineVat {
        category,
        basis_points,
    }
}

fn line() -> LineInput {
    LineInput {
        description: " Work ".into(),
        quantity: "1.5".into(),
        unit: "hour".into(),
        unit_price: "80.00".into(),
        vat: vat("S", 2100),
        kind: None,
        optional: None,
        tiers: None,
    }
}

fn header(edit: impl Fn(&mut HeaderInput)) -> HeaderInput {
    let mut input = HeaderInput {
        client_id: Uuid::from_u128(7),
        locale: None,
        discount_basis_points: None,
        notes: None,
        buyer_reference: None,
    };
    edit(&mut input);
    input
}

fn found(result: AppError) -> Found {
    let AppError::Validation { fields } = result else {
        unreachable!("{result:?}")
    };
    fields.into_iter().map(|f| (f.field, f.code)).collect()
}

fn line_errors(edit: impl Fn(&mut LineInput)) -> Found {
    let mut input = line();
    edit(&mut input);
    found(validate_line(&input).unwrap_err())
}

fn header_errors(kind: &str, client: Option<ClientInfo>, input: HeaderInput) -> Found {
    found(validate_header(Some(kind), &input, client).unwrap_err())
}

fn resolved(input: HeaderInput, client: ClientInfo) -> ResolvedHeader {
    validate_header(None, &input, Some(client)).unwrap()
}

fn pairs(expected: &[(&str, Code)]) -> Found {
    expected.iter().map(|(f, c)| (f.to_string(), *c)).collect()
}

#[test]
fn a_valid_line_is_normalized() {
    let valid = validate_line(&line()).unwrap();
    assert_eq!(valid.description, "Work");
    assert_eq!(valid.quantity, Quantity::parse("1.5").unwrap());
    assert_eq!(valid.unit, Unit::Hour);
    let price = UnitPrice::parse("80", Currency::Eur).unwrap();
    assert_eq!(valid.unit_price, price);
    assert_eq!(valid.vat, VatRate::nl_standard());
    let audit = json!({
        "description": "Work",
        "quantity": "1.5",
        "unit": "hour",
        "unit_price": "80",
        "vat": { "category": "S", "basis_points": 2100 },
        "kind": "item", "optional": false, "tiers": [],
    });
    assert_eq!(valid.audit(), audit);
}

#[test]
fn descriptions_are_trimmed_and_one_to_two_thousand_characters() {
    let longest = "é".repeat(2000);
    for (raw, stored) in [
        (format!("  {longest} "), longest.as_str()),
        ("A".into(), "A"),
    ] {
        let input = LineInput {
            description: raw,
            ..line()
        };
        assert_eq!(validate_line(&input).unwrap().description, stored);
    }
    for bad in [String::new(), "   ".into(), "x".repeat(2001)] {
        let errors = line_errors(|i| i.description = bad.clone());
        assert_eq!(errors, pairs(&[("line.description", INVALID_LENGTH)]));
    }
}

#[test]
fn quantities_prices_and_units_use_their_parsers() {
    for bad in ["1,5", "", "abc", "1e2", "0.00001", "1000000000.0001"] {
        let errors = line_errors(|i| i.quantity = bad.into());
        assert_eq!(errors, pairs(&[("line.quantity", INVALID_QUANTITY)]));
    }
    for bad in ["1,5", "", "abc", "1e2", "0.00001", "10000000000.0001"] {
        let errors = line_errors(|i| i.unit_price = bad.into());
        assert_eq!(errors, pairs(&[("line.unit_price", INVALID_PRICE)]));
    }
    for bad in ["bucket", "", "Hour"] {
        let errors = line_errors(|i| i.unit = bad.into());
        assert_eq!(errors, pairs(&[("line.unit", INVALID_UNIT)]));
    }
    let input = LineInput {
        quantity: "-2".into(),
        unit_price: "0.0125".into(),
        unit: "lump_sum".into(),
        ..line()
    };
    let valid = validate_line(&input).unwrap();
    assert_eq!(valid.quantity.value().to_string(), "-2");
    assert_eq!(valid.unit_price.amount().to_string(), "0.0125");
    assert_eq!(valid.unit, Unit::LumpSum);
}

#[test]
fn vat_needs_a_known_category_and_a_matching_rate() {
    use VatCategory::*;
    let codes = [
        ("S", Standard),
        ("Z", Zero),
        ("E", Exempt),
        ("AE", ReverseCharge),
    ];
    let codes = codes
        .into_iter()
        .chain([("K", IntraCommunity), ("G", Export)]);
    for (code, category) in codes.chain([("O", OutsideScope)]) {
        assert_eq!(vat_category(code), Some(category));
        let points = if code == "S" { 900 } else { 0 };
        let input = LineInput {
            vat: vat(code, points),
            ..line()
        };
        let valid = validate_line(&input).unwrap();
        assert_eq!(valid.vat, VatRate::new(category, points).unwrap());
    }
    for code in ["s", "X", "", "VAT"] {
        assert_eq!(vat_category(code), None);
    }
    for (code, points) in [("S", 0), ("S", 10_001), ("Z", 900), ("X", 0), ("s", 2100)] {
        let errors = line_errors(|i| i.vat = vat(code, points));
        assert_eq!(errors, pairs(&[("line.vat", INVALID_RATE)]));
    }
}

#[test]
fn every_line_error_is_collected_in_order() {
    let errors = line_errors(|i| {
        i.description = String::new();
        i.quantity = "1,5".into();
        i.unit = "bucket".into();
        i.unit_price = "abc".into();
        i.vat.basis_points = 0;
    });
    let expected = pairs(&[
        ("line.description", INVALID_LENGTH),
        ("line.quantity", INVALID_QUANTITY),
        ("line.unit", INVALID_UNIT),
        ("line.unit_price", INVALID_PRICE),
        ("line.vat", INVALID_RATE),
    ]);
    assert_eq!(errors, expected);
}

#[test]
fn kinds_are_quote_or_invoice() {
    assert_eq!(KINDS, ["quote", "invoice"]);
    for kind in KINDS {
        assert!(is_kind(kind));
        assert!(validate_header(Some(kind), &header(|_| {}), Some(EN)).is_ok());
    }
    for bad in ["", "Quote", "credit", " quote"] {
        assert!(!is_kind(bad));
        let errors = header_errors(bad, Some(EN), header(|_| {}));
        assert_eq!(errors, pairs(&[("kind", INVALID_KIND)]));
    }
}

#[test]
fn the_client_must_exist_and_be_active() {
    let expected = ResolvedHeader {
        client_id: Uuid::from_u128(7),
        locale: Locale::En,
        discount_basis_points: None,
        notes: None,
    };
    assert_eq!(resolved(header(|_| {}), EN), expected);
    let errors = header_errors("quote", None, header(|_| {}));
    assert_eq!(errors, pairs(&[("client_id", UNKNOWN_CLIENT)]));
    let errors = header_errors("quote", Some(ARCHIVED), header(|_| {}));
    assert_eq!(errors, pairs(&[("client_id", CLIENT_ARCHIVED)]));
}

#[test]
fn the_locale_defaults_to_the_client_document_language() {
    assert_eq!(resolved(header(|_| {}), NL).locale, Locale::Nl);
    assert_eq!(
        resolved(header(|i| i.locale = s("nl")), EN).locale,
        Locale::Nl
    );
    assert_eq!(
        resolved(header(|i| i.locale = s("en")), NL).locale,
        Locale::En
    );
    for bad in ["NL", "de", ""] {
        let errors = header_errors("quote", Some(EN), header(|i| i.locale = s(bad)));
        assert_eq!(errors, pairs(&[("locale", INVALID_LOCALE)]));
    }
}

#[test]
fn discounts_are_zero_to_ten_thousand_basis_points() {
    for points in [0, 1, 500, 9_999, 10_000] {
        let input = header(|i| i.discount_basis_points = Some(points));
        assert_eq!(resolved(input, EN).discount_basis_points, Some(points));
    }
    for bad in [10_001, u32::MAX] {
        let input = header(|i| i.discount_basis_points = Some(bad));
        let errors = header_errors("quote", Some(EN), input);
        assert_eq!(
            errors,
            pairs(&[("discount_basis_points", INVALID_DISCOUNT)])
        );
    }
}

#[test]
fn notes_are_trimmed_blank_is_none_and_at_most_four_thousand() {
    let longest = "n".repeat(4000);
    let input = header(|i| i.notes = s(&format!(" {longest} ")));
    assert_eq!(resolved(input, EN).notes, Some(longest));
    assert_eq!(resolved(header(|i| i.notes = s("   ")), EN).notes, None);
    let input = header(|i| i.notes = s(&"n".repeat(4001)));
    let errors = header_errors("quote", Some(EN), input);
    assert_eq!(errors, pairs(&[("notes", INVALID_LENGTH)]));
}

#[test]
fn every_header_error_is_collected_in_order() {
    let input = header(|i| {
        i.locale = s("fr");
        i.discount_basis_points = Some(20_000);
        i.notes = s(&"n".repeat(4001));
    });
    let expected = pairs(&[
        ("kind", INVALID_KIND),
        ("client_id", CLIENT_ARCHIVED),
        ("locale", INVALID_LOCALE),
        ("discount_basis_points", INVALID_DISCOUNT),
        ("notes", INVALID_LENGTH),
    ]);
    assert_eq!(header_errors("x", Some(ARCHIVED), input), expected);
}

#[test]
fn headers_normalize_without_the_client() {
    let input = header(|i| {
        i.locale = s("en");
        i.discount_basis_points = Some(250);
        i.notes = s(" Thanks ");
    });
    let expected = ValidHeader {
        client_id: Uuid::from_u128(7),
        locale: Some(Locale::En),
        discount_basis_points: Some(250),
        notes: s("Thanks"),
    };
    assert_eq!(normalize_header(&input), Ok(expected));
    assert_eq!(normalize_header(&header(|_| {})).unwrap().locale, None);
    let errors = found(normalize_header(&header(|i| i.locale = s("xx"))).unwrap_err());
    assert_eq!(errors, pairs(&[("locale", INVALID_LOCALE)]));
}
