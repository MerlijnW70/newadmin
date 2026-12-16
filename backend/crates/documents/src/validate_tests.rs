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
    LineInput::item(" Work ", "1.5", "hour", "80.00", vat("S", 2100))
}

fn header(edit: impl Fn(&mut HeaderInput)) -> HeaderInput {
    let mut input = HeaderInput {
        client_id: Uuid::from_u128(7),
        locale: None,
        discount_basis_points: None,
        notes: None,
        buyer_reference: None,
        subject: None,
        intro: None,
    };
    edit(&mut input);
    input
}

fn found(result: AppError) -> Found {
    let AppError::Validation { fields } = result else {
        panic!("expected AppError::Validation, got {result:?}")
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
        "details": null, "period": null, "tier_mode": "unit",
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
    assert_eq!(KINDS, [DocumentKind::Quote, DocumentKind::Invoice]);
    for kind in KINDS {
        assert!(is_kind(kind.as_str()));
        assert!(validate_header(Some(kind.as_str()), &header(|_| {}), Some(EN)).is_ok());
    }
    for bad in ["", "Quote", "credit", " quote", "credit_note"] {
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
        subject: None,
        intro: None,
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
        subject: None,
        intro: None,
    };
    assert_eq!(normalize_header(&input), Ok(expected));
    assert_eq!(normalize_header(&header(|_| {})).unwrap().locale, None);
    let errors = found(normalize_header(&header(|i| i.locale = s("xx"))).unwrap_err());
    assert_eq!(errors, pairs(&[("locale", INVALID_LOCALE)]));
}

fn period(start: &str, end: &str, label: &str) -> Option<PeriodInput> {
    let part = |text: &str| (!text.is_empty()).then(|| text.to_string());
    Some(PeriodInput {
        start: part(start),
        end: part(end),
        label: part(label),
    })
}

type PeriodCase = (Option<PeriodInput>, &'static [(&'static str, Code)]);

fn date(text: &str) -> Date {
    Date::parse(text).unwrap()
}

#[test]
fn a_period_needs_valid_ordered_dates_and_a_short_label() {
    let accepted = |input: Option<PeriodInput>| {
        let line = LineInput {
            period: input,
            ..line()
        };
        validate_line(&line).unwrap().period
    };
    let full = Period {
        start: date("2026-03-01"),
        end: Some(date("2026-03-31")),
        label: s("Periode"),
    };
    assert_eq!(
        accepted(period("2026-03-01", "2026-03-31", " Periode ")),
        Some(full)
    );
    let same = Period {
        start: date("2026-03-01"),
        end: Some(date("2026-03-01")),
        label: Some("L".repeat(60)),
    };
    let longest = "L".repeat(60);
    assert_eq!(
        accepted(period("2026-03-01", "2026-03-01", &longest)),
        Some(same)
    );
    let single = Period {
        start: date("2026-03-01"),
        end: None,
        label: None,
    };
    assert_eq!(accepted(period(" 2026-03-01 ", " ", "  ")), Some(single));
    assert_eq!(accepted(period("", "", "")), None);
    assert_eq!(accepted(None), None);
    let cases: [PeriodCase; 6] = [
        (
            period("2026-03-01", "2026-02-28", ""),
            &[("line.period.end", PERIOD_END_BEFORE_START)],
        ),
        (
            period("", "", "Periode"),
            &[("line.period.label", PERIOD_LABEL_NEEDS_DATE)],
        ),
        (
            period("", "2026-03-31", "Periode"),
            &[
                ("line.period.start", REQUIRED),
                ("line.period.label", PERIOD_LABEL_NEEDS_DATE),
            ],
        ),
        (
            period("2026-02-31", "2026-13-01", &"L".repeat(61)),
            &[
                ("line.period.start", INVALID_DATE),
                ("line.period.end", INVALID_DATE),
                ("line.period.label", INVALID_LENGTH),
            ],
        ),
        (
            period("2026-03-01", "x", ""),
            &[("line.period.end", INVALID_DATE)],
        ),
        (
            period("2026-3-1", "", ""),
            &[("line.period.start", INVALID_DATE)],
        ),
    ];
    for (input, expected) in cases {
        let found = line_errors(|line| line.period = input.clone());
        assert_eq!(found, pairs(expected), "{input:?}");
    }
}

#[test]
fn details_are_trimmed_blank_is_none_and_at_most_four_thousand() {
    let details = |text: &str| {
        let line = LineInput {
            details: s(text),
            ..line()
        };
        validate_line(&line).map(|valid| valid.details)
    };
    let longest = "é".repeat(MAX_DETAILS_CHARS);
    assert_eq!(details(&format!(" {longest}\n")), Ok(Some(longest)));
    assert_eq!(details("Line one\nLine two"), Ok(s("Line one\nLine two")));
    assert_eq!(details(" \n "), Ok(None));
    let too_long = found(details(&"é".repeat(4001)).unwrap_err());
    assert_eq!(too_long, pairs(&[("line.details", INVALID_LENGTH)]));
    assert_eq!((MAX_DETAILS_CHARS, MAX_PERIOD_LABEL_CHARS), (4000, 60));
}

#[test]
fn the_audit_holds_the_details_the_period_and_the_mode() {
    let input = LineInput {
        details: s("Both sides"),
        period: period("2026-03-01", "2026-03-31", "Periode"),
        ..line()
    };
    let valid = validate_line(&input).unwrap();
    let audit = valid.audit();
    assert_eq!(audit["details"], "Both sides");
    let expected = json!({ "start": "2026-03-01", "end": "2026-03-31", "label": "Periode" });
    assert_eq!(audit["period"], expected);
    assert_eq!(audit["tier_mode"], "unit");
    let columns = (s("2026-03-01"), s("2026-03-31"), s("Periode"));
    assert_eq!(valid.period_columns(), columns);
    let single = LineInput {
        period: period("2026-03-01", "", ""),
        ..line()
    };
    let valid = validate_line(&single).unwrap();
    assert_eq!(valid.period_columns(), (s("2026-03-01"), None, None));
    assert_eq!(valid.audit()["period"]["end"], json!(null));
    assert_eq!(
        validate_line(&line()).unwrap().period_columns(),
        (None, None, None)
    );
}
