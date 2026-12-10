use kernel::money::{Currency, Quantity, UnitPrice, VatCategory, VatRate};
use kernel::{AppError, AppResult, FieldError, Locale};

use crate::extras::{Descriptions, extras};
use crate::model::{
    ClientInfo, HeaderInput, LineInput, LineVat, ResolvedHeader, ValidHeader, ValidLine,
};
use crate::unit::Unit;

pub const KINDS: [&str; 2] = ["quote", "invoice"];
pub const MAX_DESCRIPTION_CHARS: usize = 2000;
pub const MAX_NOTES_CHARS: usize = 4000;
pub const MAX_DISCOUNT_BASIS_POINTS: u32 = 10_000;

pub(crate) type Spec = (&'static str, &'static str, &'static str);

const KIND: Spec = ("kind", "invalid_kind", "Kind must be quote or invoice");
const DESCRIPTION: Spec = (
    "line.description",
    "invalid_length",
    "Description must be 1 to 2000 characters",
);
const QUANTITY: Spec = ("line.quantity", "invalid_quantity", "Quantity is invalid");
const PRICE: Spec = ("line.unit_price", "invalid_price", "Unit price is invalid");
const VAT: Spec = ("line.vat", "invalid_rate", "VAT rate is invalid");
const CLIENT: Spec = ("client_id", "unknown_client", "Client does not exist");
const ARCHIVED: Spec = ("client_id", "client_archived", "Client is archived");
const DISCOUNT: Spec = (
    "discount_basis_points",
    "invalid_discount",
    "Discount must be 0 to 10000 basis points",
);
const NOTES: Spec = ("notes", "invalid_length", "Notes are too long");

pub(crate) struct Errors(pub(crate) Vec<FieldError>);

impl Errors {
    pub(crate) fn check<T>(&mut self, (field, code, message): Spec, value: Option<T>) -> Option<T> {
        if value.is_none() {
            self.0.push(FieldError {
                field: field.into(),
                code,
                message: message.into(),
            });
        }
        value
    }

    fn absorb<T>(&mut self, result: AppResult<T>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                if let AppError::Validation { fields } = error {
                    self.0.extend(fields);
                }
                None
            }
        }
    }

    fn finish<T>(self, value: Option<T>) -> AppResult<T> {
        value.ok_or(AppError::Validation { fields: self.0 })
    }
}

pub fn is_kind(value: &str) -> bool {
    KINDS.contains(&value)
}

pub fn vat_category(code: &str) -> Option<VatCategory> {
    match code {
        "S" => Some(VatCategory::Standard),
        "Z" => Some(VatCategory::Zero),
        "E" => Some(VatCategory::Exempt),
        "AE" => Some(VatCategory::ReverseCharge),
        "K" => Some(VatCategory::IntraCommunity),
        "G" => Some(VatCategory::Export),
        "O" => Some(VatCategory::OutsideScope),
        _ => None,
    }
}

fn description(value: &str, descriptions: Descriptions) -> Option<String> {
    let value = value.trim();
    let length = value.chars().count();
    (descriptions.minimum()..=MAX_DESCRIPTION_CHARS)
        .contains(&length)
        .then(|| value.to_string())
}

fn vat(input: &LineVat) -> Option<VatRate> {
    let category = vat_category(&input.category)?;
    VatRate::new(category, input.basis_points).ok()
}

pub(crate) fn line_rules(
    input: &LineInput,
    document_kind: Option<&str>,
    descriptions: Descriptions,
) -> AppResult<ValidLine> {
    let mut errors = Errors(Vec::new());
    let description = errors.check(DESCRIPTION, description(&input.description, descriptions));
    let quantity = errors.check(QUANTITY, Quantity::parse(&input.quantity).ok());
    let unit = errors.absorb(Unit::parse_field(&input.unit, "line.unit"));
    let price = UnitPrice::parse(&input.unit_price, Currency::Eur).ok();
    let unit_price = errors.check(PRICE, price);
    let vat = errors.check(VAT, vat(&input.vat));
    let extras = extras(input, unit_price, document_kind, &mut errors);
    let valid = match (description, quantity, unit, unit_price, vat, extras) {
        (Some(description), Some(quantity), Some(unit), Some(unit_price), Some(vat), Some(e)) => {
            Some(ValidLine {
                description,
                quantity,
                unit,
                unit_price,
                vat,
                kind: e.kind,
                optional: e.optional,
                tiers: e.tiers,
            })
        }
        _ => None,
    };
    errors.finish(valid)
}

pub fn validate_line(input: &LineInput) -> AppResult<ValidLine> {
    line_rules(input, None, Descriptions::Required)
}

fn discount(value: Option<u32>) -> Option<Option<u32>> {
    value.map_or(Some(None), |value| {
        (value <= MAX_DISCOUNT_BASIS_POINTS).then_some(Some(value))
    })
}

fn notes(value: Option<&str>) -> Option<Option<String>> {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        None => Some(None),
        Some(value) => (value.chars().count() <= MAX_NOTES_CHARS).then(|| Some(value.to_string())),
    }
}

fn header_fields(input: &HeaderInput, errors: &mut Errors) -> Option<ValidHeader> {
    let locale = match input.locale.as_deref() {
        None => Some(None),
        Some(value) => errors
            .absorb(Locale::parse_field(value, "locale"))
            .map(Some),
    };
    let discount = errors.check(DISCOUNT, discount(input.discount_basis_points));
    let notes = errors.check(NOTES, notes(input.notes.as_deref()));
    Some(ValidHeader {
        client_id: input.client_id,
        locale: locale?,
        discount_basis_points: discount?,
        notes: notes?,
    })
}

pub fn normalize_header(input: &HeaderInput) -> AppResult<ValidHeader> {
    let mut errors = Errors(Vec::new());
    let valid = header_fields(input, &mut errors);
    errors.finish(valid)
}

pub fn validate_header(
    kind: Option<&str>,
    input: &HeaderInput,
    client: Option<ClientInfo>,
) -> AppResult<ResolvedHeader> {
    let mut errors = Errors(Vec::new());
    let kind = kind.map_or(Some(()), |kind| {
        errors.check(KIND, is_kind(kind).then_some(()))
    });
    let client = errors.check(CLIENT, client);
    let client =
        client.and_then(|client| errors.check(ARCHIVED, (!client.archived).then_some(client)));
    let header = header_fields(input, &mut errors);
    let resolved = match (kind, client, header) {
        (Some(()), Some(client), Some(header)) => Some(ResolvedHeader {
            client_id: header.client_id,
            locale: header.locale.unwrap_or(client.document_locale),
            discount_basis_points: header.discount_basis_points,
            notes: header.notes,
        }),
        _ => None,
    };
    errors.finish(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sqlx::types::Uuid;

    type Found = Vec<(String, &'static str)>;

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

    fn pairs(expected: &[(&str, &'static str)]) -> Found {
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
            assert_eq!(errors, pairs(&[("line.description", "invalid_length")]));
        }
    }

    #[test]
    fn quantities_prices_and_units_use_their_parsers() {
        for bad in ["1,5", "", "abc", "1e2", "0.00001", "1000000000.0001"] {
            let errors = line_errors(|i| i.quantity = bad.into());
            assert_eq!(errors, pairs(&[("line.quantity", "invalid_quantity")]));
        }
        for bad in ["1,5", "", "abc", "1e2", "0.00001", "10000000000.0001"] {
            let errors = line_errors(|i| i.unit_price = bad.into());
            assert_eq!(errors, pairs(&[("line.unit_price", "invalid_price")]));
        }
        for bad in ["bucket", "", "Hour"] {
            let errors = line_errors(|i| i.unit = bad.into());
            assert_eq!(errors, pairs(&[("line.unit", "invalid_unit")]));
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
            assert_eq!(errors, pairs(&[("line.vat", "invalid_rate")]));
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
            ("line.description", "invalid_length"),
            ("line.quantity", "invalid_quantity"),
            ("line.unit", "invalid_unit"),
            ("line.unit_price", "invalid_price"),
            ("line.vat", "invalid_rate"),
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
            assert_eq!(errors, pairs(&[("kind", "invalid_kind")]));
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
        assert_eq!(errors, pairs(&[("client_id", "unknown_client")]));
        let errors = header_errors("quote", Some(ARCHIVED), header(|_| {}));
        assert_eq!(errors, pairs(&[("client_id", "client_archived")]));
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
            assert_eq!(errors, pairs(&[("locale", "invalid_locale")]));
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
                pairs(&[("discount_basis_points", "invalid_discount")])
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
        assert_eq!(errors, pairs(&[("notes", "invalid_length")]));
    }

    #[test]
    fn every_header_error_is_collected_in_order() {
        let input = header(|i| {
            i.locale = s("fr");
            i.discount_basis_points = Some(20_000);
            i.notes = s(&"n".repeat(4001));
        });
        let expected = pairs(&[
            ("kind", "invalid_kind"),
            ("client_id", "client_archived"),
            ("locale", "invalid_locale"),
            ("discount_basis_points", "invalid_discount"),
            ("notes", "invalid_length"),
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
        assert_eq!(errors, pairs(&[("locale", "invalid_locale")]));
    }
}
