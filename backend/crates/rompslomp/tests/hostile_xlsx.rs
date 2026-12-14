#![cfg(test)]

use std::io::{Cursor, Write};
use std::time::{Duration, Instant};

use importer::batch::MAX_DOCUMENTS;
use kernel::codes::SPREADSHEET_TOO_LARGE;
use kernel::{AppError, FieldError};
use rompslomp::xlsx::{ExportRow, REQUIRED, read_invoice_export};
use rompslomp::xlsx_bounds::{
    LAST_ROW, MAX_COLUMNS, MAX_ENTRIES, MAX_ENTRY_BYTES, MAX_RATIO, MAX_TOTAL_BYTES, Refusal,
    check_archive, entries_fit,
};
use rust_xlsxwriter::Workbook;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const MIB: u64 = 1024 * 1024;

fn too_large() -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: "file".into(),
            code: SPREADSHEET_TOO_LARGE,
            detail: None,
            message: "The spreadsheet is larger than 20000 rows, 64 columns or the archive limits"
                .into(),
        }],
    }
}

fn field_code(error: &AppError) -> &str {
    match error {
        AppError::Validation { fields } => fields[0].code.as_str(),
        _ => "",
    }
}

fn archive(entries: &[(&str, &[u8], CompressionMethod)]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes, method) in entries {
        let options = SimpleFileOptions::default().compression_method(*method);
        writer.start_file(*name, options).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn sheet(cells: &[(u32, u16, &str)]) -> Vec<u8> {
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    for (row, column, value) in cells {
        sheet.write_string(*row, *column, *value).unwrap();
    }
    book.save_to_buffer().unwrap()
}

fn export(top: u32, left: u16, rows: &[(u32, u16, &'static str)]) -> Vec<u8> {
    let mut cells: Vec<(u32, u16, &str)> = REQUIRED
        .iter()
        .enumerate()
        .map(|(index, name)| (top, left + u16::try_from(index).unwrap(), *name))
        .collect();
    cells.extend_from_slice(rows);
    sheet(&cells)
}

#[test]
fn e4_a_sparse_sheet_is_refused_without_a_dense_range() {
    let bytes = sheet(&[(0, 0, "A1"), (1_048_575, 16_383, "XFD1048576")]);
    let started = Instant::now();
    let read = read_invoice_export(&bytes);
    assert!(started.elapsed() < Duration::from_secs(2));
    let error = read.unwrap_err();
    assert_eq!(error, too_large());
    assert_eq!(
        (field_code(&error), error.status_code()),
        ("spreadsheet_too_large", 422)
    );
}

#[test]
fn e4_the_row_cap_admits_a_header_plus_one_over_the_batch() {
    assert_eq!(LAST_ROW, 20_001);
    assert_eq!(usize::try_from(LAST_ROW).unwrap(), MAX_DOCUMENTS + 1);
    let last = read_invoice_export(&export(0, 0, &[(LAST_ROW, 0, "F-1")])).unwrap();
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].number, "F-1");
    let beyond = read_invoice_export(&export(0, 0, &[(LAST_ROW + 1, 0, "F-1")]));
    assert_eq!(beyond, Err(too_large()));
}

#[test]
fn e4_column_sixty_four_is_refused() {
    assert_eq!(MAX_COLUMNS, 64);
    let inside = read_invoice_export(&export(0, 0, &[(1, 63, "far")])).unwrap();
    assert_eq!(inside.len(), 1);
    let beyond = read_invoice_export(&export(0, 0, &[(1, 64, "far")]));
    assert_eq!(beyond, Err(too_large()));
}

#[test]
fn r4_rows_keep_their_columns_when_the_sheet_does_not_start_at_a1() {
    let rows = [(4, 2, "F-7"), (4, 10, "Nederland"), (6, 9, "Klant 7")];
    let read = read_invoice_export(&export(2, 2, &rows)).unwrap();
    let first = ExportRow {
        number: "F-7".into(),
        country: "Nederland".into(),
        ..ExportRow::default()
    };
    let second = ExportRow {
        company_name: "Klant 7".into(),
        ..ExportRow::default()
    };
    assert_eq!(read, vec![first, second]);
    let none = read_invoice_export(&export(3, 1, &[])).unwrap();
    assert_eq!(none, Vec::new());
}

#[test]
fn r4_an_empty_sheet_misses_its_columns() {
    let error = read_invoice_export(&sheet(&[])).unwrap_err();
    assert_eq!(field_code(&error), "missing_column");
}

#[test]
fn e5_a_sixty_mebibyte_entry_is_refused_before_calamine() {
    let large = vec![b'x'; usize::try_from(60 * MIB).unwrap()];
    let bytes = archive(&[("xl/huge.bin", &large, CompressionMethod::Stored)]);
    assert_eq!(check_archive(&bytes), Err(Refusal::TooLarge));
    assert_eq!(read_invoice_export(&bytes), Err(too_large()));
}

#[test]
fn e5_a_compression_ratio_above_two_hundred_is_refused_before_calamine() {
    let zeros = vec![0u8; usize::try_from(MIB).unwrap()];
    let bytes = archive(&[("xl/zeros.bin", &zeros, CompressionMethod::Deflated)]);
    assert!(bytes.len() < (MIB / MAX_RATIO) as usize);
    assert_eq!(check_archive(&bytes), Err(Refusal::TooLarge));
    assert_eq!(read_invoice_export(&bytes), Err(too_large()));
}

#[test]
fn e5_more_than_sixty_four_entries_are_refused() {
    let names: Vec<String> = (0..=MAX_ENTRIES).map(|index| format!("e{index}")).collect();
    let entries: Vec<(&str, &[u8], CompressionMethod)> = names
        .iter()
        .map(|name| (name.as_str(), &b"x"[..], CompressionMethod::Stored))
        .collect();
    let refused = archive(&entries);
    assert_eq!(check_archive(&refused), Err(Refusal::TooLarge));
    assert_eq!(read_invoice_export(&refused), Err(too_large()));
    let fits = archive(&entries[..MAX_ENTRIES]);
    assert_eq!(check_archive(&fits), Ok(()));
    let unreadable = read_invoice_export(&fits).unwrap_err();
    assert_eq!(field_code(&unreadable), "invalid_file");
    assert_eq!(check_archive(b"not a zip"), Err(Refusal::Unreadable));
    let error = read_invoice_export(b"not a zip").unwrap_err();
    assert_eq!(field_code(&error), "invalid_file");
}

#[test]
fn e5_declared_sizes_are_bounded_per_entry_in_total_and_by_ratio() {
    assert_eq!(
        (MAX_ENTRY_BYTES, MAX_TOTAL_BYTES, MAX_RATIO),
        (50 * MIB, 100 * MIB, 200)
    );
    assert!(entries_fit(&[]));
    assert!(entries_fit(&[(0, 0)]));
    assert!(entries_fit(&[(MAX_ENTRY_BYTES, MAX_ENTRY_BYTES)]));
    assert!(!entries_fit(&[(MAX_ENTRY_BYTES + 1, MAX_ENTRY_BYTES)]));
    let half = (MAX_ENTRY_BYTES, MAX_ENTRY_BYTES);
    assert!(entries_fit(&[half, half]));
    assert!(!entries_fit(&[half, half, (1, 1)]));
    assert!(entries_fit(&[(1, u64::MAX)]));
    assert!(entries_fit(&[(MAX_RATIO * 10, 10)]));
    assert!(!entries_fit(&[(MAX_RATIO * 10 + 1, 10)]));
    assert!(!entries_fit(&[(1, 0)]));
    assert!(entries_fit(&vec![(1, 1); MAX_ENTRIES]));
    assert!(!entries_fit(&vec![(1, 1); MAX_ENTRIES + 1]));
}
