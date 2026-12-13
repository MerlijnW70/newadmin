use clients::{AddressInput, ClientInput};
use documents::{LineInput, LineVat};
use kernel::{AppError, AppResult};
use numbering::Kind;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::codes::BATCH_TOO_LARGE;

pub const MAX_CLIENTS: usize = 5000;
pub const MAX_DOCUMENTS: usize = 20_000;
pub const MAX_DOCUMENT_LINES: usize = 500;
pub const MAX_NUMBER_CHARS: usize = 40;
pub const MAX_EXTERNAL_ID_CHARS: usize = 100;
pub const MAX_SOURCE_STATUS_CHARS: usize = 40;
pub const DEFAULT_UNIT: &str = "piece";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportSource {
    Manual,
    Rompslomp,
    RompslompXlsx,
}

impl ImportSource {
    pub fn as_str(self) -> &'static str {
        match self {
            ImportSource::Manual => "manual",
            ImportSource::Rompslomp => "rompslomp",
            ImportSource::RompslompXlsx => "rompslomp_xlsx",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ImportClient {
    pub external_id: String,
    pub kind: String,
    pub name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub vat_number: Option<String>,
    pub coc_number: Option<String>,
    #[serde(default)]
    pub address: AddressInput,
    pub payment_term_days: Option<i32>,
    pub document_locale: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ImportLine {
    pub description: String,
    pub quantity: String,
    pub unit: Option<String>,
    pub unit_price: String,
    pub vat: LineVat,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SourceTotals {
    pub tax_exclusive: String,
    pub vat_total: String,
    pub payable: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ImportDocument {
    pub external_id: String,
    pub kind: Kind,
    pub number: String,
    pub client_external_id: String,
    #[schema(format = Date)]
    pub issue_date: String,
    #[schema(format = Date)]
    pub due_date: Option<String>,
    #[schema(format = Date)]
    pub valid_until: Option<String>,
    pub source_status: Option<String>,
    pub locale: Option<String>,
    pub notes: Option<String>,
    pub lines: Vec<ImportLine>,
    pub source_totals: Option<SourceTotals>,
    pub source_paid: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ImportBatch {
    pub clients: Vec<ImportClient>,
    pub documents: Vec<ImportDocument>,
}

pub fn batch_too_large() -> AppError {
    AppError::Conflict {
        code: BATCH_TOO_LARGE,
        message: "A batch holds at most 5000 clients, 20000 documents and 500 lines a document"
            .into(),
    }
}

pub fn check_size(batch: &ImportBatch) -> AppResult<()> {
    let lines_fit = batch
        .documents
        .iter()
        .all(|document| document.lines.len() <= MAX_DOCUMENT_LINES);
    if batch.clients.len() <= MAX_CLIENTS && batch.documents.len() <= MAX_DOCUMENTS && lines_fit {
        Ok(())
    } else {
        Err(batch_too_large())
    }
}

pub fn client_input(client: &ImportClient) -> ClientInput {
    ClientInput {
        kind: client.kind.clone(),
        name: client.name.clone(),
        email: client.email.clone(),
        phone: client.phone.clone(),
        vat_number: client.vat_number.clone(),
        coc_number: client.coc_number.clone(),
        address: client.address.clone(),
        payment_term_days: client.payment_term_days,
        notes: None,
        document_locale: client.document_locale.clone(),
    }
}

pub fn line_input(line: &ImportLine) -> LineInput {
    LineInput {
        description: line.description.clone(),
        quantity: line.quantity.clone(),
        unit: line.unit.clone().unwrap_or_else(|| DEFAULT_UNIT.into()),
        unit_price: line.unit_price.clone(),
        vat: line.vat.clone(),
        kind: None,
        optional: None,
        tiers: None,
    }
}

pub fn external_id_fits(value: &str) -> bool {
    (1..=MAX_EXTERNAL_ID_CHARS).contains(&value.chars().count())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(id: &str) -> ImportClient {
        ImportClient {
            external_id: id.into(),
            kind: "person".into(),
            name: "Test Person".into(),
            email: Some("p@example.test".into()),
            phone: Some("+31 6".into()),
            vat_number: Some("NL000099998B57".into()),
            coc_number: Some("00000001".into()),
            address: AddressInput {
                city: Some("Teststad".into()),
                ..AddressInput::default()
            },
            payment_term_days: Some(14),
            document_locale: Some("en".into()),
        }
    }

    fn line(unit: Option<&str>) -> ImportLine {
        ImportLine {
            description: "Work".into(),
            quantity: "2".into(),
            unit: unit.map(String::from),
            unit_price: "10.00".into(),
            vat: LineVat {
                category: "S".into(),
                basis_points: 2100,
            },
        }
    }

    fn document(lines: usize) -> ImportDocument {
        ImportDocument {
            external_id: "d".into(),
            kind: Kind::Invoice,
            number: "1".into(),
            client_external_id: "c".into(),
            issue_date: "2026-01-02".into(),
            due_date: None,
            valid_until: None,
            source_status: None,
            locale: None,
            notes: None,
            lines: vec![line(None); lines],
            source_totals: None,
            source_paid: None,
        }
    }

    fn sized(clients: usize, documents: usize, lines: usize) -> ImportBatch {
        let mut documents = vec![document(0); documents];
        if let Some(first) = documents.first_mut() {
            first.lines = vec![line(None); lines];
        }
        ImportBatch {
            clients: vec![client("c"); clients],
            documents,
        }
    }

    #[test]
    fn sources_have_their_strings() {
        assert_eq!(ImportSource::Manual.as_str(), "manual");
        assert_eq!(ImportSource::Rompslomp.as_str(), "rompslomp");
        let parsed: ImportSource = serde_json::from_str("\"rompslomp\"").unwrap();
        assert_eq!(parsed, ImportSource::Rompslomp);
        assert_eq!(ImportSource::RompslompXlsx.as_str(), "rompslomp_xlsx");
        let parsed: ImportSource = serde_json::from_str("\"rompslomp_xlsx\"").unwrap();
        assert_eq!(parsed, ImportSource::RompslompXlsx);
    }

    #[test]
    fn batches_have_limits() {
        assert_eq!(check_size(&sized(5000, 1, 500)), Ok(()));
        assert_eq!(check_size(&sized(0, 20_000, 0)), Ok(()));
        for batch in [sized(5001, 1, 0), sized(0, 20_001, 0), sized(0, 1, 501)] {
            let error = check_size(&batch).unwrap_err();
            assert_eq!(error.code(), "batch_too_large");
            assert_eq!(error.status_code(), 409);
        }
        assert_eq!(MAX_NUMBER_CHARS, 40);
        assert_eq!(MAX_SOURCE_STATUS_CHARS, 40);
    }

    #[test]
    fn clients_and_lines_map_to_the_manual_inputs() {
        let input = client_input(&client("c1"));
        assert_eq!(input.kind, "person");
        assert_eq!(input.name, "Test Person");
        assert_eq!(input.email.as_deref(), Some("p@example.test"));
        assert_eq!(input.phone.as_deref(), Some("+31 6"));
        assert_eq!(input.vat_number.as_deref(), Some("NL000099998B57"));
        assert_eq!(input.coc_number.as_deref(), Some("00000001"));
        assert_eq!(input.address.city.as_deref(), Some("Teststad"));
        assert_eq!(input.payment_term_days, Some(14));
        assert_eq!(input.notes, None);
        assert_eq!(input.document_locale.as_deref(), Some("en"));
        let mapped = line_input(&line(None));
        assert_eq!(mapped.unit, "piece");
        assert_eq!(mapped.description, "Work");
        assert_eq!(mapped.quantity, "2");
        assert_eq!(mapped.unit_price, "10.00");
        assert_eq!(mapped.vat, line(None).vat);
        assert_eq!(
            (mapped.kind, mapped.optional, mapped.tiers),
            (None, None, None)
        );
        assert_eq!(line_input(&line(Some("hour"))).unit, "hour");
    }

    #[test]
    fn external_ids_are_one_to_a_hundred_characters() {
        assert!(external_id_fits("a"));
        assert!(external_id_fits(&"é".repeat(100)));
        assert!(!external_id_fits(""));
        assert!(!external_id_fits(&"a".repeat(101)));
    }
}
