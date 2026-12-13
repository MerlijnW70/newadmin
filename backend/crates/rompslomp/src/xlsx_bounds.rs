use std::collections::BTreeMap;
use std::io::{Cursor, Read, Seek};

use calamine::{Data, DataRef, Reader, Xlsx, XlsxError};
use importer::batch::MAX_DOCUMENTS;
use zip::ZipArchive;

pub const MAX_ENTRIES: usize = 64;
pub const MAX_ENTRY_BYTES: u64 = 50 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: u64 = 100 * 1024 * 1024;
pub const MAX_RATIO: u64 = 200;
pub const LAST_ROW: u32 = MAX_DOCUMENTS as u32 + 1;
pub const MAX_COLUMNS: u32 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Unreadable,
    TooLarge,
}

pub fn entries_fit(entries: &[(u64, u64)]) -> bool {
    let mut total = 0;
    for (size, compressed) in entries {
        if *size > MAX_ENTRY_BYTES || *size > MAX_RATIO.saturating_mul(*compressed) {
            return false;
        }
        total += *size;
    }
    entries.len() <= MAX_ENTRIES && total <= MAX_TOTAL_BYTES
}

pub fn check_archive(bytes: &[u8]) -> Result<(), Refusal> {
    let archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| Refusal::Unreadable)?;
    if archive.len() > MAX_ENTRIES {
        return Err(Refusal::TooLarge);
    }
    let mut entries = Vec::with_capacity(archive.len());
    for index in 0..archive.len() {
        let entry = archive
            .by_index_data(index)
            .map_err(|_| Refusal::Unreadable)?;
        entries.push((entry.size(), entry.compressed_size()));
    }
    if entries_fit(&entries) {
        Ok(())
    } else {
        Err(Refusal::TooLarge)
    }
}

fn place(row: Vec<(u32, Data)>, first: u32) -> Vec<Data> {
    let width = row.iter().map(|(column, _)| column - first + 1).max();
    let mut cells = vec![Data::Empty; width.unwrap_or_default() as usize];
    for (column, value) in row {
        if let Some(cell) = cells.get_mut((column - first) as usize) {
            *cell = value;
        }
    }
    cells
}

pub fn first_sheet_rows<RS: Read + Seek>(
    workbook: &mut Xlsx<RS>,
) -> Result<Vec<Vec<Data>>, Refusal> {
    let name = workbook.sheet_names().first().cloned();
    let name = name.ok_or(Refusal::Unreadable)?;
    let mut reader = match workbook.worksheet_cells_reader(&name) {
        Ok(reader) => reader,
        Err(XlsxError::NotAWorksheet(_)) => return Ok(Vec::new()),
        Err(_) => return Err(Refusal::Unreadable),
    };
    let mut rows: BTreeMap<u32, Vec<(u32, Data)>> = BTreeMap::new();
    let mut first = u32::MAX;
    while let Some(cell) = reader.next_cell().map_err(|_| Refusal::Unreadable)? {
        let (row, column) = cell.get_position();
        if row > LAST_ROW || column >= MAX_COLUMNS {
            return Err(Refusal::TooLarge);
        }
        if *cell.get_value() == DataRef::Empty {
            continue;
        }
        first = first.min(column);
        let value = Data::from(cell.get_value().clone());
        rows.entry(row).or_default().push((column, value));
    }
    Ok(rows.into_values().map(|row| place(row, first)).collect())
}
