use kernel::Code;
use kernel::codes::{
    CLIENT_ARCHIVED, INVALID_DISCOUNT, INVALID_KIND, INVALID_LENGTH, INVALID_PRICE,
    INVALID_QUANTITY, INVALID_RATE,
};
use kernel::money::{Currency, Quantity, UnitPrice, VatCategory, VatRate};
use kernel::{AppError, AppResult, FieldError, Locale};

use crate::codes::UNKNOWN_CLIENT;
use crate::extras::{Descriptions, extras};
use crate::model::{
    ClientInfo, HeaderInput, LineInput, LineVat, ResolvedHeader, ValidHeader, ValidLine,
};
use crate::unit::Unit;

pub const KINDS: [&str; 2] = ["quote", "invoice"];
pub const MAX_DESCRIPTION_CHARS: usize = 2000;
pub const MAX_NOTES_CHARS: usize = 4000;
pub const MAX_DISCOUNT_BASIS_POINTS: u32 = 10_000;

pub(crate) type Spec = (&'static str, Code, &'static str);

const KIND: Spec = ("kind", INVALID_KIND, "Kind must be quote or invoice");
const DESCRIPTION: Spec = (
    "line.description",
    INVALID_LENGTH,
    "Description must be 1 to 2000 characters",
);
const QUANTITY: Spec = ("line.quantity", INVALID_QUANTITY, "Quantity is invalid");
const PRICE: Spec = ("line.unit_price", INVALID_PRICE, "Unit price is invalid");
const VAT: Spec = ("line.vat", INVALID_RATE, "VAT rate is invalid");
const CLIENT: Spec = ("client_id", UNKNOWN_CLIENT, "Client does not exist");
const ARCHIVED: Spec = ("client_id", CLIENT_ARCHIVED, "Client is archived");
const DISCOUNT: Spec = (
    "discount_basis_points",
    INVALID_DISCOUNT,
    "Discount must be 0 to 10000 basis points",
);
const NOTES: Spec = ("notes", INVALID_LENGTH, "Notes are too long");

pub(crate) struct Errors(pub(crate) Vec<FieldError>);

impl Errors {
    pub(crate) fn check<T>(&mut self, (field, code, message): Spec, value: Option<T>) -> Option<T> {
        if value.is_none() {
            self.0.push(FieldError {
                field: field.into(),
                code,
                detail: None,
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
#[path = "validate_tests.rs"]
mod tests;
