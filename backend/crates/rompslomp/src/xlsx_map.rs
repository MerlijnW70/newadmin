use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use clients::AddressInput;
use importer::{
    Action, ActionCounts, ClientPlan, DocumentPlan, ImportBatch, ImportClient, ImportDocument,
    ImportError, ImportReport, RecordKind, SourceTotals,
};
use kernel::AppResult;
use kernel::Code;
use kernel::date::Date;
use numbering::Kind;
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
        kind: Kind::Invoice,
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
                kind: Kind::Invoice,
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
mod tests {
    use importer::{ImportCounts, ImportSource};

    use super::*;
    use crate::xlsx_lines::{INVALID_LINE, UNSUPPORTED_UNIT};

    const X: Code = Code::new("x");
    const Y: Code = Code::new("y");
    const Z: Code = Code::new("z");

    const LINE: &str =
        "2x | Werk | € 10,00 p.st. | € 20,00 excl. btw | Btw: hoog (21%) | € 24,20 incl. btw";

    fn row(number: &str, client: &str, date: &str) -> ExportRow {
        ExportRow {
            number: number.into(),
            status: Some("Open".into()),
            date: date.into(),
            tax_exclusive: "20.00".into(),
            payable: "24.20".into(),
            vat_total: "4.20".into(),
            lines: LINE.into(),
            client_number: client.into(),
            company_name: "Testbedrijf BV".into(),
            client_name: Some("Jan Test".into()),
            email: Some("info@example.test".into()),
            street: Some("Teststraat 1".into()),
            postal_code: Some("1234 AB".into()),
            city: Some("Teststad".into()),
            country: "Nederland".into(),
            vat_number: Some("NL000099998B57".into()),
            due_date: Some("2026-02-01".into()),
            notes: Some("Bedankt".into()),
            ..ExportRow::default()
        }
    }

    fn paid(total: Option<&str>, payable: &str) -> Result<Option<String>, ImportError> {
        let row = ExportRow {
            paid_total: total.map(String::from),
            payable: payable.into(),
            ..row("7", "k1", "2026-01-02")
        };
        source_status(&row)
    }

    fn some(text: &str) -> Result<Option<String>, ImportError> {
        Ok(Some(text.into()))
    }

    #[test]
    fn r4_clients_map_every_column() {
        let client = map_client(&row("1", "k1", "2026-01-02")).unwrap();
        let expected = ImportClient {
            external_id: "k1".into(),
            kind: "company".into(),
            name: "Testbedrijf BV".into(),
            email: Some("info@example.test".into()),
            phone: None,
            vat_number: Some("NL000099998B57".into()),
            coc_number: None,
            address: AddressInput {
                street: Some("Teststraat 1".into()),
                postal_code: Some("1234 AB".into()),
                city: Some("Teststad".into()),
                country_code: Some("NL".into()),
            },
            payment_term_days: None,
            document_locale: None,
        };
        assert_eq!(client, expected);
        let person = ExportRow {
            company_name: String::new(),
            country: String::new(),
            ..row("1", "k2", "2026-01-02")
        };
        let client = map_client(&person).unwrap();
        assert_eq!(
            (client.kind.as_str(), client.name.as_str()),
            ("person", "Jan Test")
        );
        assert_eq!(client.address.country_code, None);
        let nameless = ExportRow {
            client_name: None,
            ..person
        };
        assert_eq!(map_client(&nameless).unwrap().name, "");
    }

    #[test]
    fn e4_countries_resolve_or_fail() {
        let irish = ExportRow {
            country: "Ierland".into(),
            ..row("1", "k1", "2026-01-02")
        };
        assert_eq!(
            map_client(&irish).unwrap().address.country_code.as_deref(),
            Some("IE")
        );
        let lost = ExportRow {
            country: "Atlantis".into(),
            ..row("1", "k9", "2026-01-02")
        };
        let error = ImportError::new(
            RecordKind::Client,
            "k9",
            "address.country_code",
            UNKNOWN_COUNTRY,
        );
        assert_eq!(map_client(&lost), Err(error.clone()));
        let (batch, errors) = map_export(&[lost]);
        assert!(batch.clients.is_empty());
        assert_eq!(batch.documents.len(), 1);
        assert_eq!(errors, vec![error]);
    }

    #[test]
    fn e4_the_newest_row_of_a_client_wins() {
        let email = |r: ExportRow, email: &str| ExportRow {
            email: Some(email.into()),
            ..r
        };
        let rows = [
            email(row("1", "k1", "2026-03-01"), "new@example.test"),
            email(row("2", "k2", "2026-01-01"), "other@example.test"),
            email(row("3", "k1", "2026-01-15"), "old@example.test"),
            email(row("4", "k2", "2026-01-01"), "same-day@example.test"),
            email(row("5", "k1", "not a date"), "broken@example.test"),
        ];
        let chosen: Vec<(&str, Option<&str>)> = latest_clients(&rows)
            .into_iter()
            .map(|r| (r.client_number.as_str(), r.email.as_deref()))
            .collect();
        let expected = vec![
            ("k1", Some("new@example.test")),
            ("k2", Some("same-day@example.test")),
        ];
        assert_eq!(chosen, expected);
        let (batch, errors) = map_export(&rows);
        assert_eq!(
            (batch.clients.len(), batch.documents.len(), errors.len()),
            (2, 5, 0)
        );
        assert_eq!(batch.clients[0].email.as_deref(), Some("new@example.test"));
    }

    #[test]
    fn r4_documents_map_every_column() {
        let document = map_document(&row("2026010007", "k1", "2026-01-02")).unwrap();
        assert_eq!(document.external_id, "invoice-2026010007");
        assert_eq!(
            (document.kind, document.number.as_str()),
            (Kind::Invoice, "2026010007")
        );
        assert_eq!(document.client_external_id, "k1");
        assert_eq!(document.issue_date, "2026-01-02");
        assert_eq!(document.due_date.as_deref(), Some("2026-02-01"));
        assert_eq!((document.valid_until, document.locale), (None, None));
        assert_eq!(document.notes.as_deref(), Some("Bedankt"));
        assert_eq!(document.source_status.as_deref(), Some("Open"));
        assert_eq!(document.lines, parse_lines(LINE).unwrap());
        let totals = SourceTotals {
            tax_exclusive: "20.00".into(),
            vat_total: "4.20".into(),
            payable: "24.20".into(),
        };
        assert_eq!(document.source_totals, Some(totals));
        assert_eq!(document_id("A-1"), "invoice-A-1");
    }

    #[test]
    fn r4_payments_decide_the_status() {
        assert_eq!(paid(None, "24.20"), some("Open"));
        assert_eq!(paid(Some("24.20"), "24.20"), some("paid"));
        assert_eq!(paid(Some("30"), "24.20"), some("paid"));
        assert_eq!(paid(Some("0"), "0"), some("paid"));
        assert_eq!(paid(Some("12.10"), "24.20"), some("partially_paid"));
        assert_eq!(paid(Some("0.01"), "x"), some("partially_paid"));
        assert_eq!(paid(Some("0"), "24.20"), some("unpaid"));
        assert_eq!(paid(Some(""), "24.20"), some("unpaid"));
        assert_eq!(paid(Some("-1"), "24.20"), some("unpaid"));
        let error = ImportError::new(
            RecordKind::Document,
            "invoice-7",
            "source_status",
            INVALID_AMOUNT,
        );
        assert_eq!(paid(Some("veel"), "24.20"), Err(error));
        assert_eq!(
            (PAID, PARTIALLY_PAID, UNPAID),
            ("paid", "partially_paid", "unpaid")
        );
    }

    #[test]
    fn r4_line_errors_become_document_errors() {
        let bad = ExportRow {
            lines: format!("{LINE}\nkapot\n{}", LINE.replace("p.st.", "uur")),
            paid_total: Some("veel".into()),
            ..row("8", "k1", "2026-01-02")
        };
        let error = |field: &str, code: Code| {
            ImportError::new(RecordKind::Document, "invoice-8", field, code)
        };
        let expected = vec![
            error("lines[1]", INVALID_LINE),
            error("lines[2].unit", UNSUPPORTED_UNIT),
            error("source_status", INVALID_AMOUNT),
        ];
        assert_eq!(map_document(&bad), Err(expected.clone()));
        let only_status = ExportRow {
            lines: LINE.into(),
            ..bad.clone()
        };
        assert_eq!(
            map_document(&only_status),
            Err(vec![error("source_status", INVALID_AMOUNT)])
        );
        let only_lines = ExportRow {
            paid_total: None,
            ..bad.clone()
        };
        assert_eq!(map_document(&only_lines).unwrap_err().len(), 2);
        let (batch, errors) = map_export(&[bad, row("9", "k1", "2026-01-02")]);
        assert_eq!(batch.documents.len(), 1);
        assert_eq!(batch.documents[0].external_id, "invoice-9");
        assert_eq!(errors, expected);
    }

    #[test]
    fn r7_parse_errors_merge_into_the_report() {
        let mut report = ImportReport {
            source: ImportSource::RompslompXlsx,
            clients: vec![ClientPlan {
                external_id: "k1".into(),
                action: Action::Create,
                target_id: None,
                matched_on: None,
            }],
            documents: vec![],
            errors: vec![],
            warnings: vec![],
            counters: vec![],
            counts: ImportCounts::default(),
        };
        let client = ImportError::new(RecordKind::Client, "k9", "address.country_code", X);
        let document =
            |field: &str| ImportError::new(RecordKind::Document, "invoice-2026-1", field, Y);
        let other = ImportError::new(RecordKind::Document, "k9", "lines[0]", Z);
        let errors = vec![
            client.clone(),
            document("lines[0]"),
            document("lines[1]"),
            client,
            other,
        ];
        merge_xlsx_errors(&mut report, errors.clone());
        assert_eq!(report.errors, errors);
        let clients: Vec<(&str, Action)> = report
            .clients
            .iter()
            .map(|p| (p.external_id.as_str(), p.action))
            .collect();
        assert_eq!(clients, [("k1", Action::Create), ("k9", Action::Error)]);
        assert!(
            report
                .clients
                .iter()
                .all(|p| p.target_id.is_none() && p.matched_on.is_none())
        );
        let documents: Vec<(&str, &str, Kind, Action)> = report
            .documents
            .iter()
            .map(|p| (p.external_id.as_str(), p.number.as_str(), p.kind, p.action))
            .collect();
        let expected = [
            ("invoice-2026-1", "2026-1", Kind::Invoice, Action::Error),
            ("k9", "k9", Kind::Invoice, Action::Error),
        ];
        assert_eq!(documents, expected);
        assert!(report.documents.iter().all(|p| p.target_id.is_none()));
        let counts = ImportCounts {
            clients: ActionCounts {
                create: 1,
                error: 1,
                ..ActionCounts::default()
            },
            documents: ActionCounts {
                error: 2,
                ..ActionCounts::default()
            },
        };
        assert_eq!(report.counts, counts);
    }
}
