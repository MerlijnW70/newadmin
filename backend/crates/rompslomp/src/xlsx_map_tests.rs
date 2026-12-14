use importer::{ImportCounts, ImportSource};

use super::*;
use crate::xlsx_lines::{INVALID_LINE, UNSUPPORTED_UNIT};

const X: Code = UNKNOWN_COUNTRY;
const Y: Code = INVALID_LINE;
const Z: Code = UNSUPPORTED_UNIT;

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
        (DocumentKind::Invoice, "2026010007")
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
    let error =
        |field: &str, code: Code| ImportError::new(RecordKind::Document, "invoice-8", field, code);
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
    let document = |field: &str| ImportError::new(RecordKind::Document, "invoice-2026-1", field, Y);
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
    let documents: Vec<(&str, &str, DocumentKind, Action)> = report
        .documents
        .iter()
        .map(|p| (p.external_id.as_str(), p.number.as_str(), p.kind, p.action))
        .collect();
    let expected = [
        (
            "invoice-2026-1",
            "2026-1",
            DocumentKind::Invoice,
            Action::Error,
        ),
        ("k9", "k9", DocumentKind::Invoice, Action::Error),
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
        ..ImportCounts::default()
    };
    assert_eq!(report.counts, counts);
}

#[test]
fn r3_the_paid_column_is_passed_through() {
    let with = |paid: Option<&str>| ExportRow {
        paid_total: paid.map(String::from),
        ..row("7", "k1", "2026-01-02")
    };
    let cases = [
        (None, None),
        (Some(""), Some("0")),
        (Some("605.00"), Some("605.00")),
        (Some("-1"), Some("-1")),
        (Some("30"), Some("30")),
    ];
    for (paid, expected) in cases {
        assert_eq!(source_paid(&with(paid)).as_deref(), expected, "{paid:?}");
    }
    let document = map_document(&with(Some("12.10"))).unwrap();
    assert_eq!(document.source_paid.as_deref(), Some("12.10"));
    assert_eq!(document.source_status.as_deref(), Some("partially_paid"));
}
