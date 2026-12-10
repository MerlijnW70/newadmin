use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use db::DbError;
use documents::model::ValidLine;
use documents::validate::normalize_header;
use documents::{HeaderInput, validate_line_for};
use kernel::money::{Currency, DocumentInput, LineAmount, Money, Totals, compute_totals, line_net};
use kernel::{AppResult, Locale};
use numbering::parse_date;
use rust_decimal::Decimal;
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::batch::{
    ImportBatch, ImportDocument, MAX_NUMBER_CHARS, MAX_SOURCE_STATUS_CHARS, SourceTotals,
    line_input,
};
use crate::clients::{id_errors, repeated};
use crate::report::{
    Action, DocumentPlan, ImportError, ImportWarning, RecordKind, TOTALS_MISMATCH,
};

pub const INVALID_NUMBER: &str = "invalid_number";
pub const INVALID_DATE: &str = "invalid_date";
pub const UNKNOWN_CLIENT: &str = "unknown_client";
pub const DUPLICATE_NUMBER: &str = "duplicate_number";
pub const NUMBER_TAKEN: &str = "number_taken";
pub const INVALID_LENGTH: &str = "invalid_length";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ValidDocument {
    pub(crate) lines: Vec<ValidLine>,
    pub(crate) locale: Option<Locale>,
    pub(crate) notes: Option<String>,
}

pub(crate) struct PlannedDocuments {
    pub(crate) plans: Vec<DocumentPlan>,
    pub(crate) valid: Vec<Option<ValidDocument>>,
    pub(crate) errors: Vec<ImportError>,
    pub(crate) warnings: Vec<ImportWarning>,
}

pub(crate) struct Known<'a> {
    pub(crate) refs: &'a HashMap<String, Uuid>,
    pub(crate) clients: &'a HashSet<&'a str>,
    pub(crate) taken: &'a HashSet<(String, String)>,
    pub(crate) repeated_ids: &'a HashSet<&'a str>,
    pub(crate) repeated_numbers: &'a HashSet<(String, String)>,
}

fn key(document: &ImportDocument) -> (String, String) {
    (document.kind.as_str().into(), document.number.clone())
}

pub(crate) fn line_field(index: usize, field: &str) -> String {
    let name = field.strip_prefix("line.").unwrap_or(field);
    format!("lines[{index}].{name}")
}

fn number_errors(document: &ImportDocument, known: &Known<'_>) -> Vec<&'static str> {
    let length = document.number.chars().count();
    let mut codes = Vec::new();
    if !(1..=MAX_NUMBER_CHARS).contains(&length) {
        codes.push(INVALID_NUMBER);
    }
    if known.repeated_numbers.contains(&key(document)) {
        codes.push(DUPLICATE_NUMBER);
    }
    if known.taken.contains(&key(document)) {
        codes.push(NUMBER_TAKEN);
    }
    codes
}

fn date_errors(document: &ImportDocument) -> Vec<&'static str> {
    let dates = [
        ("issue_date", Some(&document.issue_date)),
        ("due_date", document.due_date.as_ref()),
        ("valid_until", document.valid_until.as_ref()),
    ];
    dates
        .into_iter()
        .filter(|(_, value)| value.is_some_and(|text| parse_date(text).is_none()))
        .map(|(field, _)| field)
        .collect()
}

pub(crate) fn check(
    document: &ImportDocument,
    known: &Known<'_>,
) -> Result<ValidDocument, Vec<ImportError>> {
    let id = document.external_id.as_str();
    let error = |field: &str, code: &str| ImportError::new(RecordKind::Document, id, field, code);
    let mut errors = id_errors(RecordKind::Document, id, known.repeated_ids);
    errors.extend(
        number_errors(document, known)
            .into_iter()
            .map(|code| error("number", code)),
    );
    errors.extend(
        date_errors(document)
            .into_iter()
            .map(|field| error(field, INVALID_DATE)),
    );
    if !known.clients.contains(document.client_external_id.as_str()) {
        errors.push(error("client_external_id", UNKNOWN_CLIENT));
    }
    let status_length = document
        .source_status
        .as_deref()
        .map_or(0, |s| s.chars().count());
    if status_length > MAX_SOURCE_STATUS_CHARS {
        errors.push(error("source_status", INVALID_LENGTH));
    }
    let header = HeaderInput {
        client_id: Uuid::nil(),
        locale: document.locale.clone(),
        discount_basis_points: None,
        notes: document.notes.clone(),
    };
    let header = normalize_header(&header)
        .map_err(|e| errors.extend(ImportError::from_fields(RecordKind::Document, id, e)))
        .ok();
    let mut lines = Vec::new();
    for (index, line) in document.lines.iter().enumerate() {
        match validate_line_for(Some(document.kind.as_str()), &line_input(line)) {
            Ok(valid) => lines.push(valid),
            Err(e) => errors.extend(
                ImportError::from_fields(RecordKind::Document, id, e)
                    .into_iter()
                    .map(|found| error(&line_field(index, &found.field), &found.code)),
            ),
        }
    }
    match header {
        Some(header) if errors.is_empty() => Ok(ValidDocument {
            lines,
            locale: header.locale,
            notes: header.notes,
        }),
        _ => Err(errors),
    }
}

pub(crate) fn totals(lines: &[ValidLine]) -> AppResult<Totals> {
    let lines = lines
        .iter()
        .map(|line| {
            Ok(LineAmount {
                net: line_net(line.quantity, line.unit_price)?,
                vat: line.vat,
            })
        })
        .collect::<AppResult<Vec<_>>>()?;
    let input = DocumentInput {
        currency: Currency::Eur,
        lines,
        discount: None,
    };
    Ok(compute_totals(&input)?)
}

fn differs(ours: Money, theirs: &str) -> bool {
    Decimal::from_str(theirs).map_or(true, |theirs| {
        theirs != Decimal::new(ours.cents(), Currency::Eur.minor_units())
    })
}

pub(crate) fn mismatches(id: &str, ours: &Totals, theirs: &SourceTotals) -> Vec<ImportWarning> {
    let fields = [
        ("tax_exclusive", ours.tax_exclusive, &theirs.tax_exclusive),
        ("vat_total", ours.vat_total, &theirs.vat_total),
        ("payable", ours.payable, &theirs.payable),
    ];
    fields
        .into_iter()
        .filter(|(_, ours, theirs)| differs(*ours, theirs))
        .map(|(field, ours, theirs)| ImportWarning {
            code: TOTALS_MISMATCH.into(),
            external_id: id.into(),
            field: field.into(),
            ours: ours.to_plain_string(),
            theirs: theirs.clone(),
        })
        .collect()
}

async fn taken_numbers(
    conn: &mut PgConnection,
    batch: &ImportBatch,
) -> AppResult<HashSet<(String, String)>> {
    let numbers: Vec<&str> = batch.documents.iter().map(|d| d.number.as_str()).collect();
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT kind, number FROM documents WHERE number = ANY($1)")
            .bind(numbers)
            .fetch_all(conn)
            .await
            .map_err(DbError::from)?;
    Ok(rows.into_iter().collect())
}

pub(crate) async fn plan_documents(
    conn: &mut PgConnection,
    batch: &ImportBatch,
    refs: &HashMap<String, Uuid>,
    clients: &HashSet<&str>,
) -> AppResult<PlannedDocuments> {
    let taken = taken_numbers(conn, batch).await?;
    let pending: Vec<&ImportDocument> = batch
        .documents
        .iter()
        .filter(|d| !refs.contains_key(&d.external_id))
        .collect();
    let keys: Vec<(String, String)> = pending.iter().map(|d| key(d)).collect();
    let mut seen = HashSet::new();
    let repeated_numbers = keys.iter().filter(|k| !seen.insert(*k)).cloned().collect();
    let repeated_ids = repeated(batch.documents.iter().map(|d| d.external_id.as_str()));
    let known = Known {
        refs,
        clients,
        taken: &taken,
        repeated_ids: &repeated_ids,
        repeated_numbers: &repeated_numbers,
    };
    let mut planned = PlannedDocuments {
        plans: Vec::new(),
        valid: Vec::new(),
        errors: Vec::new(),
        warnings: Vec::new(),
    };
    for document in &batch.documents {
        let target_id = known.refs.get(&document.external_id).copied();
        let (action, valid) = match target_id {
            Some(_) => (Action::AlreadyImported, None),
            None => match check(document, &known) {
                Ok(valid) => {
                    if let Some(theirs) = &document.source_totals {
                        let ours = totals(&valid.lines)?;
                        let found = mismatches(&document.external_id, &ours, theirs);
                        planned.warnings.extend(found);
                    }
                    (Action::Create, Some(valid))
                }
                Err(errors) => {
                    planned.errors.extend(errors);
                    (Action::Error, None)
                }
            },
        };
        planned.plans.push(DocumentPlan {
            external_id: document.external_id.clone(),
            kind: document.kind,
            number: document.number.clone(),
            action,
            target_id,
        });
        planned.valid.push(valid);
    }
    Ok(planned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eur(cents: i64) -> Money {
        Money::from_cents(cents, Currency::Eur)
    }

    fn ours() -> Totals {
        Totals {
            lines_net: eur(10_000),
            allowance_total: eur(0),
            tax_exclusive: eur(10_000),
            vat_total: eur(2_100),
            payable: eur(12_100),
            breakdown: Vec::new(),
        }
    }

    fn theirs(tax_exclusive: &str, vat_total: &str, payable: &str) -> SourceTotals {
        SourceTotals {
            tax_exclusive: tax_exclusive.into(),
            vat_total: vat_total.into(),
            payable: payable.into(),
        }
    }

    fn fields(found: Vec<ImportWarning>) -> Vec<(String, String, String)> {
        found
            .into_iter()
            .map(|w| (w.field, w.ours, w.theirs))
            .collect()
    }

    #[test]
    fn totals_are_compared_by_value() {
        assert!(mismatches("d", &ours(), &theirs("100", "21.0", "121.000")).is_empty());
        let found = mismatches("d", &ours(), &theirs("100.01", "x", "-121.00"));
        let expected = vec![
            ("tax_exclusive".into(), "100.00".into(), "100.01".into()),
            ("vat_total".into(), "21.00".into(), "x".into()),
            ("payable".into(), "121.00".into(), "-121.00".into()),
        ];
        assert_eq!(fields(found.clone()), expected);
        assert!(
            found
                .iter()
                .all(|w| w.code == TOTALS_MISMATCH && w.external_id == "d")
        );
    }

    #[test]
    fn line_fields_name_their_position() {
        assert_eq!(line_field(0, "line.quantity"), "lines[0].quantity");
        assert_eq!(line_field(12, "line.vat"), "lines[12].vat");
        assert_eq!(line_field(3, "other"), "lines[3].other");
    }
}
