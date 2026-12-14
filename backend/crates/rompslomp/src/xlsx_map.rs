use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use clients::AddressInput;
use documents::DocumentKind;
use importer::{
    Action, ActionCounts, ClientPlan, DocumentPlan, ImportBatch, ImportClient, ImportDocument,
    ImportError, ImportReport, RecordKind, SourceTotals,
};
use kernel::AppResult;
use kernel::Code;
use kernel::date::Date;
use rust_decimal::Decimal;

use crate::countries::country_code;
use crate::xlsx::{ExportRow, read_invoice_export};
use crate::xlsx_lines::{LineError, parse_lines};

pub const UNKNOWN_COUNTRY: Code = Code::new("unknown_country");
pub use kernel::codes::INVALID_AMOUNT;
pub const PAID: &str = "paid";
pub const PARTIALLY_PAID: &str = "partially_paid";
pub const UNPAID: &str = "unpaid";

pub const DOCUMENT_PREFIX: &str = "invoice-";

pub fn document_id(number: &str) -> String {
    format!("{DOCUMENT_PREFIX}{number}")
}

fn date_key(row: &ExportRow) -> (bool, &str) {
    (Date::parse(&row.date).is_some(), row.date.as_str())
}

pub fn latest_clients(rows: &[ExportRow]) -> Vec<&ExportRow> {
    let mut order: Vec<&str> = Vec::new();
    let mut chosen: HashMap<&str, &ExportRow> = HashMap::new();
    for row in rows {
        let number = row.client_number.as_str();
        match chosen.get(number) {
            Some(current) if date_key(current) > date_key(row) => {}
            Some(_) => {
                chosen.insert(number, row);
            }
            None => {
                order.push(number);
                chosen.insert(number, row);
            }
        }
    }
    order
        .into_iter()
        .filter_map(|number| chosen.get(number).copied())
        .collect()
}

pub fn map_client(row: &ExportRow) -> Result<ImportClient, ImportError> {
    let unknown = || {
        let id = &row.client_number;
        ImportError::new(
            RecordKind::Client,
            id,
            "address.country_code",
            UNKNOWN_COUNTRY,
        )
    };
    let country_code = match row.country.as_str() {
        "" => None,
        name => Some(country_code(name).ok_or_else(unknown)?.to_string()),
    };
    let company = !row.company_name.is_empty();
    let name = if company {
        row.company_name.clone()
    } else {
        row.client_name.clone().unwrap_or_default()
    };
    Ok(ImportClient {
        external_id: row.client_number.clone(),
        kind: if company { "company" } else { "person" }.into(),
        name,
        email: row.email.clone(),
        phone: None,
        vat_number: row.vat_number.clone(),
        coc_number: None,
        address: AddressInput {
            street: row.street.clone(),
            postal_code: row.postal_code.clone(),
            city: row.city.clone(),
            country_code,
        },
        payment_term_days: None,
        document_locale: None,
    })
}

pub fn source_status(row: &ExportRow) -> Result<Option<String>, ImportError> {
    let Some(paid) = row.paid_total.as_deref() else {
        return Ok(row.status.clone());
    };
    let paid = match paid {
        "" => Some(Decimal::ZERO),
        text => Decimal::from_str(text).ok(),
    };
    let id = document_id(&row.number);
    let invalid = || ImportError::new(RecordKind::Document, &id, "source_status", INVALID_AMOUNT);
    let paid = paid.ok_or_else(invalid)?;
    let payable = Decimal::from_str(&row.payable).ok();
    let status = if payable.is_some_and(|payable| paid >= payable) {
        PAID
    } else if paid > Decimal::ZERO {
        PARTIALLY_PAID
    } else {
        UNPAID
    };
    Ok(Some(status.into()))
}

pub fn source_paid(row: &ExportRow) -> Option<String> {
    row.paid_total.as_deref().map(|paid| match paid {
        "" => "0".into(),
        text => text.into(),
    })
}

pub fn map_document(row: &ExportRow) -> Result<ImportDocument, Vec<ImportError>> {
    let id = document_id(&row.number);
    let mut errors = Vec::new();
    let lines = parse_lines(&row.lines).map_err(|found| {
        let error = |e: &LineError| ImportError::new(RecordKind::Document, &id, &e.field, e.code);
        errors.extend(found.iter().map(error));
    });
    let status = source_status(row).map_err(|error| errors.push(error));
    let (Ok(lines), Ok(source_status)) = (lines, status) else {
        return Err(errors);
    };
    Ok(ImportDocument {
        external_id: id,
        kind: DocumentKind::Invoice,
        number: row.number.clone(),
        client_external_id: row.client_number.clone(),
        issue_date: row.date.clone(),
        due_date: row.due_date.clone(),
        valid_until: None,
        source_status,
        locale: None,
        notes: row.notes.clone(),
        lines,
        source_totals: Some(SourceTotals {
            tax_exclusive: row.tax_exclusive.clone(),
            vat_total: row.vat_total.clone(),
            payable: row.payable.clone(),
        }),
        source_paid: source_paid(row),
    })
}

pub fn map_export(rows: &[ExportRow]) -> (ImportBatch, Vec<ImportError>) {
    let mut errors = Vec::new();
    let mut clients = Vec::new();
    for row in latest_clients(rows) {
        match map_client(row) {
            Ok(client) => clients.push(client),
            Err(error) => errors.push(error),
        }
    }
    let mut documents = Vec::new();
    for row in rows {
        match map_document(row) {
            Ok(document) => documents.push(document),
            Err(found) => errors.extend(found),
        }
    }
    (ImportBatch { clients, documents }, errors)
}

pub fn read_batch(bytes: &[u8]) -> AppResult<(ImportBatch, Vec<ImportError>)> {
    Ok(map_export(&read_invoice_export(bytes)?))
}

pub fn merge_xlsx_errors(report: &mut ImportReport, errors: Vec<ImportError>) {
    let mut seen = HashSet::new();
    for error in &errors {
        let id = error.external_id.clone();
        if !seen.insert((error.record_kind.as_str(), id.clone())) {
            continue;
        }
        match error.record_kind {
            RecordKind::Client => report.clients.push(ClientPlan {
                external_id: id,
                action: Action::Error,
                target_id: None,
                matched_on: None,
            }),
            RecordKind::Document => report.documents.push(DocumentPlan {
                number: id.strip_prefix(DOCUMENT_PREFIX).unwrap_or(&id).into(),
                external_id: id,
                kind: DocumentKind::Invoice,
                action: Action::Error,
                target_id: None,
            }),
        }
    }
    report.errors.extend(errors);
    report.counts.clients = ActionCounts::of(report.clients.iter().map(|plan| plan.action));
    report.counts.documents = ActionCounts::of(report.documents.iter().map(|plan| plan.action));
}

#[cfg(test)]
#[path = "xlsx_map_tests.rs"]
mod tests;
