use kernel::Code;
use kernel::codes::{
    CLIENT_ARCHIVED, INVALID_DATE, INVALID_DISCOUNT, INVALID_KIND, INVALID_LENGTH, INVALID_PRICE,
    INVALID_QUANTITY, INVALID_RATE, REQUIRED,
};
use kernel::date::Date;
use kernel::money::{Currency, Quantity, UnitPrice, VatCategory, VatRate};
use kernel::{AppError, AppResult, FieldError, Locale};

use crate::codes::{
    PERIOD_END_BEFORE_START, PERIOD_LABEL_NEEDS_DATE, PERIOD_NOT_ALLOWED, SUBJECT_SINGLE_LINE,
    UNKNOWN_CLIENT,
};
use crate::extras::{Descriptions, LineKind, extras};
use crate::kind::DocumentKind;
use crate::model::{
    ClientInfo, HeaderInput, LineInput, LineVat, Period, PeriodInput, ResolvedHeader, ValidHeader,
    ValidLine,
};
use crate::unit::Unit;

pub const KINDS: [DocumentKind; 2] = [DocumentKind::Quote, DocumentKind::Invoice];
pub const MAX_DESCRIPTION_CHARS: usize = 2000;
pub const MAX_NOTES_CHARS: usize = 4000;
pub const MAX_DISCOUNT_BASIS_POINTS: u32 = 10_000;
pub const MAX_DETAILS_CHARS: usize = 4000;
pub const MAX_PERIOD_LABEL_CHARS: usize = 60;
pub const MAX_SUBJECT_CHARS: usize = 200;
pub const MAX_INTRO_CHARS: usize = 4000;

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
const SUBJECT: Spec = (
    "subject",
    INVALID_LENGTH,
    "A subject must be at most 200 characters",
);
const SUBJECT_LINE: Spec = ("subject", SUBJECT_SINGLE_LINE, "A subject is one line");
const INTRO: Spec = (
    "intro",
    INVALID_LENGTH,
    "An intro must be at most 4000 characters",
);
const DETAILS: Spec = (
    "line.details",
    INVALID_LENGTH,
    "Details must be at most 4000 characters",
);
const START: Spec = ("line.period.start", INVALID_DATE, "Start date is invalid");
const END: Spec = ("line.period.end", INVALID_DATE, "End date is invalid");
const LABEL: Spec = (
    "line.period.label",
    INVALID_LENGTH,
    "A date label must be at most 60 characters",
);
const END_BEFORE_START: Spec = (
    "line.period.end",
    PERIOD_END_BEFORE_START,
    "The end date is before the start date",
);
const LABEL_NEEDS_DATE: Spec = (
    "line.period.label",
    PERIOD_LABEL_NEEDS_DATE,
    "A date label needs a date",
);
const END_NEEDS_START: Spec = (
    "line.period.start",
    REQUIRED,
    "An end date needs a start date",
);
const DISCOUNT_PERIOD: Spec = (
    "line.period",
    PERIOD_NOT_ALLOWED,
    "A discount line has no date",
);

pub(crate) struct Errors(pub(crate) Vec<FieldError>);

impl Errors {
    pub(crate) fn check<T>(&mut self, (field, code, message): Spec, value: Option<T>) -> Option<T> {
        if value.is_none() {
            self.0.push(FieldError::new(field, code, message));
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
    DocumentKind::parse(value).is_some_and(|kind| KINDS.contains(&kind))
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

fn text(value: Option<&str>, max: usize) -> Option<Option<String>> {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        None => Some(None),
        Some(value) => (value.chars().count() <= max).then(|| Some(value.to_string())),
    }
}

fn date(value: Option<&str>) -> Option<Option<Date>> {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        None => Some(None),
        Some(value) => Date::parse(value).map(Some),
    }
}

fn dated(
    start: Date,
    end: Option<Date>,
    label: Option<String>,
    errors: &mut Errors,
) -> Option<Period> {
    let ordered = end.is_none_or(|end| end >= start);
    errors.check(END_BEFORE_START, ordered.then_some(()))?;
    Some(Period { start, end, label })
}

pub(crate) fn period(
    input: Option<&PeriodInput>,
    kind: Option<LineKind>,
    errors: &mut Errors,
) -> Option<Option<Period>> {
    let Some(input) = input else {
        return Some(None);
    };
    let start = errors.check(START, date(input.start.as_deref()));
    let end = errors.check(END, date(input.end.as_deref()));
    let label = errors.check(LABEL, text(input.label.as_deref(), MAX_PERIOD_LABEL_CHARS));
    let (start, end, label) = (start?, end?, label?);
    let Some(start) = start else {
        let no_end = errors.check(END_NEEDS_START, end.is_none().then_some(()));
        let no_label = errors.check(LABEL_NEEDS_DATE, label.is_none().then_some(()));
        return no_end.and(no_label).map(|()| None);
    };
    let allowed = kind != Some(LineKind::Discount);
    errors.check(DISCOUNT_PERIOD, allowed.then_some(()))?;
    dated(start, end, label, errors).map(Some)
}

fn vat(input: &LineVat) -> Option<VatRate> {
    let category = vat_category(&input.category)?;
    VatRate::new(category, input.basis_points).ok()
}

pub(crate) fn line_rules(
    input: &LineInput,
    document_kind: Option<DocumentKind>,
    descriptions: Descriptions,
) -> AppResult<ValidLine> {
    let mut errors = Errors(Vec::new());
    let description = errors.check(DESCRIPTION, description(&input.description, descriptions));
    let quantity = errors.check(QUANTITY, Quantity::parse(&input.quantity).ok());
    let unit = errors.absorb(Unit::parse_field(&input.unit, "line.unit"));
    let price = UnitPrice::parse(&input.unit_price, Currency::Eur).ok();
    let unit_price = errors.check(PRICE, price);
    let vat = errors.check(VAT, vat(&input.vat));
    let extras = extras(input, unit_price, quantity, document_kind, &mut errors);
    let details = errors.check(DETAILS, text(input.details.as_deref(), MAX_DETAILS_CHARS));
    let valid = match (
        description,
        quantity,
        unit,
        unit_price,
        vat,
        extras,
        details,
    ) {
        (
            Some(description),
            Some(quantity),
            Some(unit),
            Some(unit_price),
            Some(vat),
            Some(e),
            Some(details),
        ) => Some(ValidLine {
            description,
            quantity,
            unit,
            unit_price: e.package.map_or(unit_price, |tier| tier.unit_price),
            vat,
            kind: e.kind,
            optional: e.optional,
            tiers: e.tiers,
            details,
            period: e.period,
            tier_mode: e.tier_mode,
        }),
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
    text(value, MAX_NOTES_CHARS)
}

fn subject(value: Option<&str>, errors: &mut Errors) -> Option<Option<String>> {
    let subject = errors.check(SUBJECT, text(value, MAX_SUBJECT_CHARS))?;
    let single = subject
        .as_deref()
        .is_none_or(|subject| !subject.contains(['\n', '\r']));
    errors.check(SUBJECT_LINE, single.then_some(subject))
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
    let subject = subject(input.subject.as_deref(), errors);
    let intro = errors.check(INTRO, text(input.intro.as_deref(), MAX_INTRO_CHARS));
    Some(ValidHeader {
        client_id: input.client_id,
        locale: locale?,
        discount_basis_points: discount?,
        notes: notes?,
        subject: subject?,
        intro: intro?,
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
            subject: header.subject,
            intro: header.intro,
        }),
        _ => None,
    };
    errors.finish(resolved)
}

#[cfg(test)]
#[path = "validate_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "validate_text_tests.rs"]
mod text_tests;
