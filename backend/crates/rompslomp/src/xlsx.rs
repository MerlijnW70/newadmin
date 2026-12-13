use std::collections::HashMap;
use std::io::Cursor;
use std::str::FromStr;

use calamine::{Data, ExcelDateTime, ExcelDateTimeType, Reader, Xlsx};
use importer::batch::MAX_DOCUMENTS;
use importer::batch_too_large;
use kernel::Code;
use kernel::codes::SPREADSHEET_TOO_LARGE;
use kernel::{AppError, AppResult, FieldError};
use rust_decimal::{Decimal, RoundingStrategy};

use crate::xlsx_lines::dutch_amount;

#[path = "xlsx_bounds.rs"]
pub mod xlsx_bounds;

use xlsx_bounds::{Refusal, check_archive, first_sheet_rows};

pub const NUMBER: &str = "Factuurnummer";
pub const STATUS: &str = "Status";
pub const DATE: &str = "Datum";
pub const DESCRIPTION: &str = "Beschrijving";
pub const TAX_EXCLUSIVE: &str = "Bedrag excl. BTW";
pub const PAYABLE: &str = "Bedrag incl. BTW";
pub const VAT_TOTAL: &str = "BTW";
pub const LINES: &str = "Factuurregels";
pub const CLIENT_NUMBER: &str = "Klantnummer";
pub const COMPANY: &str = "Klant bedrijfsnaam";
pub const CLIENT_NAME: &str = "Klant naam";
pub const EMAIL: &str = "Klant emailadres";
pub const STREET: &str = "Klant adres";
pub const POSTAL_CODE: &str = "Klant postcode";
pub const CITY: &str = "Klant plaats";
pub const COUNTRY: &str = "Klant land";
pub const VAT_NUMBER: &str = "Klant btw-nummer";
pub const DUE_DATE: &str = "Vervaldatum";
pub const NOTES: &str = "Opmerking op factuur";
pub const PAID: &str = "Betaald Totaal";
pub const INVALID_FILE: Code = Code::new("invalid_file");
pub const LAST_SERIAL: f64 = 2_958_466.0;

pub const MISSING_COLUMN: Code = Code::new("missing_column");

pub const REQUIRED: [&str; 9] = [
    NUMBER,
    DATE,
    TAX_EXCLUSIVE,
    PAYABLE,
    VAT_TOTAL,
    LINES,
    CLIENT_NUMBER,
    COMPANY,
    COUNTRY,
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExportRow {
    pub number: String,
    pub status: Option<String>,
    pub date: String,
    pub description: Option<String>,
    pub tax_exclusive: String,
    pub payable: String,
    pub vat_total: String,
    pub lines: String,
    pub client_number: String,
    pub company_name: String,
    pub client_name: Option<String>,
    pub email: Option<String>,
    pub street: Option<String>,
    pub postal_code: Option<String>,
    pub city: Option<String>,
    pub country: String,
    pub vat_number: Option<String>,
    pub due_date: Option<String>,
    pub notes: Option<String>,
    pub paid_total: Option<String>,
}

fn file_error(code: Code, detail: Option<&'static str>, message: &str) -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: "file".into(),
            code,
            detail,
            message: message.into(),
        }],
    }
}

fn invalid_file() -> AppError {
    file_error(
        INVALID_FILE,
        None,
        "The file is not a readable xlsx workbook",
    )
}

fn refused(refusal: Refusal) -> AppError {
    match refusal {
        Refusal::Unreadable => invalid_file(),
        Refusal::TooLarge => file_error(
            SPREADSHEET_TOO_LARGE,
            None,
            "The spreadsheet is larger than 20000 rows, 64 columns or the archive limits",
        ),
    }
}

pub fn float_text(value: f64) -> String {
    format!("{value}")
}

pub fn serial_date(value: f64) -> Option<String> {
    (1.0..LAST_SERIAL).contains(&value).then(|| {
        let moment = ExcelDateTime::new(value, ExcelDateTimeType::DateTime, false);
        calendar(&moment)
    })
}

fn calendar(moment: &ExcelDateTime) -> String {
    let (year, month, day, ..) = moment.to_ymd_hms_milli();
    format!("{year:04}-{month:02}-{day:02}")
}

pub fn cents(value: Decimal) -> String {
    let mut value = value.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    value.rescale(2);
    value.to_string()
}

pub fn text_amount(text: &str) -> Option<String> {
    let text = text.trim().trim_start_matches('€').trim();
    let plain = if text.contains(',') {
        dutch_amount(text)?
    } else {
        text.to_string()
    };
    Decimal::from_str(&plain)
        .ok()
        .map(|value| value.to_string())
}

pub fn text(cell: &Data) -> String {
    match cell {
        Data::String(value) => value.trim().to_string(),
        Data::Float(value) => float_text(*value),
        Data::Int(value) => value.to_string(),
        Data::Bool(value) => value.to_string(),
        Data::DateTime(moment) => calendar(moment),
        Data::DateTimeIso(value) | Data::DurationIso(value) => value.clone(),
        Data::Error(_) | Data::Empty => String::new(),
    }
}

pub fn date(cell: &Data) -> String {
    match cell {
        Data::Float(value) => serial_date(*value).unwrap_or_else(|| text(cell)),
        Data::Int(value) => serial_date(*value as f64).unwrap_or_else(|| text(cell)),
        Data::DateTimeIso(value) => value.chars().take(10).collect(),
        other => text(other),
    }
}

pub fn amount(cell: &Data) -> String {
    let parsed = match cell {
        Data::Float(value) => Decimal::from_str(&float_text(*value)).ok().map(cents),
        Data::Int(value) => Some(cents(Decimal::from(*value))),
        Data::String(value) => text_amount(value),
        _ => None,
    };
    parsed.unwrap_or_else(|| text(cell))
}

fn filled(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

fn blank(cell: &Data) -> bool {
    text(cell).is_empty()
}

struct Columns(HashMap<String, usize>);

impl Columns {
    fn find(header: &[Data]) -> AppResult<Columns> {
        let mut columns = HashMap::new();
        for (index, cell) in header.iter().enumerate() {
            if let Data::String(name) = cell {
                columns.entry(name.clone()).or_insert(index);
            }
        }
        match REQUIRED.iter().find(|name| !columns.contains_key(**name)) {
            Some(name) => Err(file_error(
                MISSING_COLUMN,
                Some(name),
                &format!("The column {name} is missing"),
            )),
            None => Ok(Columns(columns)),
        }
    }

    fn cell<'a>(&self, row: &'a [Data], name: &str) -> &'a Data {
        let found = self.0.get(name).and_then(|index| row.get(*index));
        found.unwrap_or(&Data::Empty)
    }

    fn text(&self, row: &[Data], name: &str) -> String {
        text(self.cell(row, name))
    }

    fn optional(&self, row: &[Data], name: &str) -> Option<String> {
        filled(self.text(row, name))
    }

    fn read(&self, row: &[Data]) -> ExportRow {
        let paid = self.0.contains_key(PAID);
        ExportRow {
            number: self.text(row, NUMBER),
            status: self.optional(row, STATUS),
            date: date(self.cell(row, DATE)),
            description: self.optional(row, DESCRIPTION),
            tax_exclusive: amount(self.cell(row, TAX_EXCLUSIVE)),
            payable: amount(self.cell(row, PAYABLE)),
            vat_total: amount(self.cell(row, VAT_TOTAL)),
            lines: self.text(row, LINES),
            client_number: self.text(row, CLIENT_NUMBER),
            company_name: self.text(row, COMPANY),
            client_name: self.optional(row, CLIENT_NAME),
            email: self.optional(row, EMAIL),
            street: self.optional(row, STREET),
            postal_code: self.optional(row, POSTAL_CODE),
            city: self.optional(row, CITY),
            country: self.text(row, COUNTRY),
            vat_number: self.optional(row, VAT_NUMBER),
            due_date: filled(date(self.cell(row, DUE_DATE))),
            notes: self.optional(row, NOTES),
            paid_total: paid.then(|| amount(self.cell(row, PAID))),
        }
    }
}

pub fn read_invoice_export(bytes: &[u8]) -> AppResult<Vec<ExportRow>> {
    check_archive(bytes).map_err(refused)?;
    let mut workbook = Xlsx::new(Cursor::new(bytes)).map_err(|_| invalid_file())?;
    let sheet = first_sheet_rows(&mut workbook).map_err(refused)?;
    let mut rows = sheet.iter().map(Vec::as_slice);
    let columns = Columns::find(rows.next().unwrap_or_default())?;
    let rows: Vec<&[Data]> = rows.filter(|row| !row.iter().all(blank)).collect();
    if rows.len() > MAX_DOCUMENTS {
        return Err(batch_too_large());
    }
    Ok(rows.into_iter().map(|row| columns.read(row)).collect())
}
