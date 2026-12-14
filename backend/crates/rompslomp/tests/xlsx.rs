#![cfg(test)]

use calamine::{CellErrorType, Data, ExcelDateTime as ReadDateTime, ExcelDateTimeType};
use documents::{Descriptions, validate_line_with};
use importer::batch::line_input;
use kernel::AppError;
use kernel::money::line_net;
use rompslomp::read_batch;
use rompslomp::xlsx::{
    ExportRow, PAID, REQUIRED, amount, cents, date, float_text, read_invoice_export, serial_date,
    text, text_amount,
};
use rompslomp::xlsx_lines::parse_lines;
use rust_decimal::Decimal;
use rust_xlsxwriter::{ExcelDateTime, Format, Workbook, Worksheet};

const LINE: &str =
    "2x | Werk | € 10,00 p.st. | € 20,00 excl. btw | Btw: hoog (21%) | € 24,20 incl. btw";

#[derive(Debug, Clone)]
enum Cell {
    Text(String),
    Number(f64),
    Date(u16, u8, u8),
}

fn t(value: &str) -> Cell {
    Cell::Text(value.into())
}

fn put(sheet: &mut Worksheet, row: u32, column: u16, cell: &Cell) {
    match cell {
        Cell::Text(value) => sheet.write_string(row, column, value).map(|_| ()),
        Cell::Number(value) => sheet.write_number(row, column, *value).map(|_| ()),
        Cell::Date(year, month, day) => {
            let moment = ExcelDateTime::from_ymd(*year, *month, *day).unwrap();
            let format = Format::new().set_num_format("yyyy-mm-dd");
            sheet
                .write_datetime_with_format(row, column, &moment, &format)
                .map(|_| ())
        }
    }
    .unwrap();
}

fn workbook(sheets: &[Vec<Vec<Cell>>]) -> Vec<u8> {
    let mut book = Workbook::new();
    for rows in sheets {
        let sheet = book.add_worksheet();
        for (r, cells) in rows.iter().enumerate() {
            for (c, cell) in cells.iter().enumerate() {
                put(
                    sheet,
                    u32::try_from(r).unwrap(),
                    u16::try_from(c).unwrap(),
                    cell,
                );
            }
        }
    }
    book.save_to_buffer().unwrap()
}

fn record() -> Vec<(&'static str, Cell)> {
    vec![
        ("Factuurnummer", Cell::Number(2026010007.0)),
        ("Status", t("Open")),
        ("Datum", Cell::Date(2026, 1, 2)),
        ("Beschrijving", t("Onderhoud")),
        ("Bedrag excl. BTW", Cell::Number(20.0)),
        ("Bedrag incl. BTW", Cell::Number(24.2)),
        ("BTW", Cell::Number(4.2)),
        ("Factuurregels", t(LINE)),
        ("Klantnummer", Cell::Number(1001.0)),
        ("Klant bedrijfsnaam", t("Testbedrijf BV")),
        ("Klant naam", t("Jan Test")),
        ("Klant emailadres", t("info@example.test")),
        ("Klant adres", t("Teststraat 1")),
        ("Klant postcode", t("1234 AB")),
        ("Klant plaats", t("Teststad")),
        ("Klant land", t("Nederland")),
        ("Klant btw-nummer", t("NL000099998B57")),
        ("Vervaldatum", Cell::Number(46054.0)),
        ("Opmerking op factuur", t("Bedankt")),
        ("Betaald Totaal", Cell::Number(24.2)),
        ("Extra", t("genegeerd")),
    ]
}

fn sheet(columns: &[(&'static str, Cell)], rows: usize) -> Vec<Vec<Cell>> {
    let header = columns.iter().map(|(name, _)| t(name)).collect();
    let row: Vec<Cell> = columns.iter().map(|(_, cell)| cell.clone()).collect();
    std::iter::once(header)
        .chain(std::iter::repeat_n(row, rows))
        .collect()
}

fn expected() -> ExportRow {
    let s = |value: &str| Some(value.to_string());
    ExportRow {
        number: "2026010007".into(),
        status: s("Open"),
        date: "2026-01-02".into(),
        description: s("Onderhoud"),
        tax_exclusive: "20.00".into(),
        payable: "24.20".into(),
        vat_total: "4.20".into(),
        lines: LINE.into(),
        client_number: "1001".into(),
        company_name: "Testbedrijf BV".into(),
        client_name: s("Jan Test"),
        email: s("info@example.test"),
        street: s("Teststraat 1"),
        postal_code: s("1234 AB"),
        city: s("Teststad"),
        country: "Nederland".into(),
        vat_number: s("NL000099998B57"),
        due_date: s("2026-02-01"),
        notes: s("Bedankt"),
        paid_total: s("24.20"),
    }
}

fn file_error(error: AppError) -> (String, String) {
    let AppError::Validation { fields } = error else {
        panic!("expected AppError::Validation, got {error:?}")
    };
    assert_eq!(fields.len(), 1);
    (fields[0].field.clone(), fields[0].wire_code())
}

#[test]
fn e3_columns_are_found_by_header_text() {
    let mut columns = record();
    let rows = read_invoice_export(&workbook(&[sheet(&columns, 1)])).unwrap();
    assert_eq!(rows, vec![expected()]);
    columns.reverse();
    let shuffled = read_invoice_export(&workbook(&[sheet(&columns, 1)])).unwrap();
    assert_eq!(shuffled, rows);
}

#[test]
fn e3_every_required_column_must_be_present() {
    let required = [
        "Factuurnummer",
        "Datum",
        "Bedrag excl. BTW",
        "Bedrag incl. BTW",
        "BTW",
        "Factuurregels",
        "Klantnummer",
        "Klant bedrijfsnaam",
        "Klant land",
    ];
    assert_eq!(REQUIRED, required);
    for name in required {
        let columns: Vec<_> = record().into_iter().filter(|(n, _)| *n != name).collect();
        let error = read_invoice_export(&workbook(&[sheet(&columns, 1)])).unwrap_err();
        let code = format!("missing_column:{name}");
        assert_eq!(file_error(error), ("file".into(), code));
    }
    let minimal: Vec<_> = record()
        .into_iter()
        .filter(|(n, _)| required.contains(n))
        .collect();
    let rows = read_invoice_export(&workbook(&[sheet(&minimal, 1)])).unwrap();
    let only_required = ExportRow {
        status: None,
        description: None,
        client_name: None,
        email: None,
        street: None,
        postal_code: None,
        city: None,
        vat_number: None,
        due_date: None,
        notes: None,
        paid_total: None,
        ..expected()
    };
    assert_eq!(rows, vec![only_required]);
    let empty = read_invoice_export(&workbook(&[vec![]])).unwrap_err();
    assert_eq!(file_error(empty).1, "missing_column:Factuurnummer");
}

#[test]
fn e3_unreadable_files_are_invalid() {
    for bytes in [b"not a workbook at all".to_vec(), Vec::new()] {
        let error = read_invoice_export(&bytes).unwrap_err();
        assert_eq!(file_error(error), ("file".into(), "invalid_file".into()));
    }
}

#[test]
fn r2_empty_rows_are_skipped_and_only_the_first_sheet_counts() {
    let columns = record();
    let mut first = sheet(&columns, 2);
    first.insert(2, vec![t(""), t("  ")]);
    let mut paid = first[1].clone();
    let index = columns.iter().position(|(n, _)| *n == PAID).unwrap();
    paid[index] = t("");
    first.push(paid);
    let other = sheet(&columns, 5);
    let rows = read_invoice_export(&workbook(&[first, other])).unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[2].paid_total.as_deref(), Some(""));
}

#[test]
fn r2_more_than_twenty_thousand_rows_is_too_large() {
    let columns: Vec<_> = record()
        .into_iter()
        .filter(|(n, _)| REQUIRED.iter().any(|r| r == n))
        .map(|(n, cell)| (n, if n == "Factuurregels" { t("x") } else { cell }))
        .collect();
    let fits = read_invoice_export(&workbook(&[sheet(&columns, 20_000)])).unwrap();
    assert_eq!(fits.len(), 20_000);
    let error = read_invoice_export(&workbook(&[sheet(&columns, 20_001)])).unwrap_err();
    assert_eq!(
        (error.code().as_str(), error.status_code()),
        ("batch_too_large", 409)
    );
}

#[test]
fn r2_dates_come_from_serials_or_date_cells() {
    assert_eq!(serial_date(46024.0).as_deref(), Some("2026-01-02"));
    assert_eq!(serial_date(46024.99).as_deref(), Some("2026-01-02"));
    assert_eq!(serial_date(1.0).as_deref(), Some("1900-01-01"));
    assert_eq!(serial_date(2_958_465.0).as_deref(), Some("9999-12-31"));
    for outside in [0.99, 2_958_466.0, -5.0] {
        assert_eq!(serial_date(outside), None);
    }
    let moment = ReadDateTime::new(46024.5, ExcelDateTimeType::DateTime, false);
    assert_eq!(date(&Data::DateTime(moment)), "2026-01-02");
    assert_eq!(date(&Data::Float(46054.0)), "2026-02-01");
    assert_eq!(date(&Data::Int(46054)), "2026-02-01");
    assert_eq!(date(&Data::Float(0.5)), "0.5");
    assert_eq!(date(&Data::Int(-3)), "-3");
    let iso = Data::DateTimeIso("2026-01-02T10:00:00".into());
    assert_eq!(date(&iso), "2026-01-02");
    assert_eq!(date(&Data::String(" 02-01-2026 ".into())), "02-01-2026");
    assert_eq!(date(&Data::Empty), "");
}

#[test]
fn r2_amounts_are_exact_to_two_decimals() {
    assert_eq!(amount(&Data::Float(0.1 + 0.2)), "0.30");
    assert_eq!(amount(&Data::Float(3630.0)), "3630.00");
    assert_eq!(amount(&Data::Float(150.65)), "150.65");
    assert_eq!(amount(&Data::Float(-60.505)), "-60.51");
    assert_eq!(
        amount(&Data::Float(1e30)),
        "1000000000000000000000000000000"
    );
    assert_eq!(amount(&Data::Int(-7)), "-7.00");
    assert_eq!(amount(&Data::String(" € 1.234,56 ".into())), "1234.56");
    assert_eq!(amount(&Data::String("3000.5".into())), "3000.5");
    assert_eq!(amount(&Data::String("veel".into())), "veel");
    assert_eq!(amount(&Data::String("1,2,3".into())), "1,2,3");
    assert_eq!(amount(&Data::Bool(true)), "true");
    assert_eq!(amount(&Data::Empty), "");
    assert_eq!(text_amount("€-5"), Some("-5".into()));
    assert_eq!(text_amount("1e3"), Some("1000".into()));
    assert_eq!(cents(Decimal::new(12345, 3)), "12.35");
    assert_eq!(cents(Decimal::new(-12345, 3)), "-12.35");
    assert_eq!(float_text(2026010007.0), "2026010007");
}

#[test]
fn r2_cells_read_as_text() {
    assert_eq!(text(&Data::String("  Open ".into())), "Open");
    assert_eq!(text(&Data::Float(1001.0)), "1001");
    assert_eq!(text(&Data::Float(4.15)), "4.15");
    assert_eq!(text(&Data::Int(12)), "12");
    assert_eq!(text(&Data::Bool(false)), "false");
    let moment = ReadDateTime::new(46024.0, ExcelDateTimeType::DateTime, false);
    assert_eq!(text(&Data::DateTime(moment)), "2026-01-02");
    assert_eq!(text(&Data::DurationIso("PT1H".into())), "PT1H");
    assert_eq!(text(&Data::DateTimeIso("2026".into())), "2026");
    assert_eq!(text(&Data::Error(CellErrorType::Div0)), "");
    assert_eq!(text(&Data::Empty), "");
}

fn imported_net(text: &str) -> (String, String, String, i64) {
    let line = parse_lines(text).unwrap().remove(0);
    let valid = validate_line_with(
        Some(documents::DocumentKind::Invoice),
        &line_input(&line),
        Descriptions::MayBeEmpty,
    )
    .unwrap();
    let net = line_net(valid.quantity, valid.unit_price).unwrap();
    (
        line.description,
        line.quantity,
        line.unit_price,
        net.cents(),
    )
}

#[test]
fn e1_a_minus_before_the_euro_sign_reconciles() {
    let line = "1.0x | Return | -€ 166,00 p.st. | -€ 166,00 excl. btw | Btw: hoog (21%) | -€ 200,86 incl. btw";
    let expected = ("Return".into(), "1.0".into(), "-166.00".into(), -16600);
    assert_eq!(imported_net(line), expected);
}

#[test]
fn e2_a_hidden_negative_quantity_gives_a_positive_net() {
    let line = "Repair surcharge | -€ 50,00 p.st. | € 50,00 excl. btw | Btw: hoog (21%) | € 60,50 incl. btw";
    let expected = (
        "Repair surcharge".into(),
        "-1".into(),
        "-50.00".into(),
        5000,
    );
    assert_eq!(imported_net(line), expected);
}

#[test]
fn e5_the_paid_column_becomes_the_paid_amount() {
    let set = |columns: &mut Vec<(&'static str, Cell)>, name: &str, cell: Cell| {
        if let Some(slot) = columns.iter_mut().find(|(n, _)| *n == name) {
            slot.1 = cell;
        }
    };
    let mut columns = record();
    set(&mut columns, "Bedrag excl. BTW", Cell::Number(500.0));
    set(&mut columns, "BTW", Cell::Number(105.0));
    set(&mut columns, "Bedrag incl. BTW", Cell::Number(605.0));
    set(&mut columns, PAID, Cell::Number(605.0));
    let mut rows = sheet(&columns, 2);
    let index = columns.iter().position(|(n, _)| *n == PAID).unwrap();
    rows[2][index] = t("");
    rows[2][0] = Cell::Number(2026010008.0);
    let (batch, errors) = read_batch(&workbook(&[rows])).unwrap();
    assert!(errors.is_empty());
    let found: Vec<(&str, Option<&str>, Option<&str>)> = batch
        .documents
        .iter()
        .map(|d| {
            let payable = d.source_totals.as_ref().map(|t| t.payable.as_str());
            (d.number.as_str(), payable, d.source_paid.as_deref())
        })
        .collect();
    let expected = [
        ("2026010007", Some("605.00"), Some("605.00")),
        ("2026010008", Some("605.00"), Some("0")),
    ];
    assert_eq!(found, expected);
    let without: Vec<_> = record().into_iter().filter(|(n, _)| *n != PAID).collect();
    let (batch, _) = read_batch(&workbook(&[sheet(&without, 1)])).unwrap();
    assert_eq!(batch.documents[0].source_paid, None);
}
