use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::ubl_read::{ReadDocument, ReadLine};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DocumentFields {
    pub kind: String,
    pub number: String,
    #[schema(format = Date)]
    pub issue_date: String,
    #[schema(format = Date)]
    pub due_date: Option<String>,
    pub currency: String,
    pub supplier_name: String,
    pub supplier_vat: Option<String>,
    pub supplier_coc: Option<String>,
    pub payee_iban: Option<String>,
    pub lines: Vec<ReadLine>,
    pub line_extension_cents: i64,
    pub tax_exclusive_cents: i64,
    pub tax_cents: i64,
    pub tax_inclusive_cents: i64,
    pub payable_cents: i64,
}

impl From<&ReadDocument> for DocumentFields {
    fn from(document: &ReadDocument) -> DocumentFields {
        DocumentFields {
            kind: document.kind.to_string(),
            number: document.number.clone(),
            issue_date: document.issue_date.clone(),
            due_date: document.due_date.clone(),
            currency: document.currency.clone(),
            supplier_name: document.supplier.name.clone(),
            supplier_vat: document.supplier.vat.clone(),
            supplier_coc: document.supplier.coc.clone(),
            payee_iban: document.payee_iban.clone(),
            lines: document.lines.clone(),
            line_extension_cents: document.line_extension_cents,
            tax_exclusive_cents: document.tax_exclusive_cents,
            tax_cents: document.tax_cents,
            tax_inclusive_cents: document.tax_inclusive_cents,
            payable_cents: document.payable_cents,
        }
    }
}

impl From<&DocumentFields> for DocumentFields {
    fn from(fields: &DocumentFields) -> DocumentFields {
        fields.clone()
    }
}
