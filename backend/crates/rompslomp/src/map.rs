use std::collections::{HashMap, HashSet};

use clients::AddressInput;
use documents::{DocumentKind, LineVat};
use importer::batch::DEFAULT_UNIT;
use importer::{
    ImportBatch, ImportClient, ImportDocument, ImportError, ImportLine, RecordKind, SourceTotals,
};
use kernel::Code;

use crate::fetch::AdapterSummary;
use crate::model::{Contact, InvoiceLine, Quotation, SalesInvoice, SourceId, VatType};
use crate::vat::{fallback_rate, vat_rate};
use crate::xlsx_map::{PAID, UNPAID};

pub const MAX_LINE_DESCRIPTION_CHARS: usize = 2000;
pub const DRAFT_STATUS: &str = "concept";
pub const EURO: &str = "eur";
pub use kernel::codes::INVALID_RATE;
pub use kernel::codes::UNSUPPORTED_CURRENCY;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Source {
    pub vat_types: Vec<VatType>,
    pub contacts: Vec<Contact>,
    pub credit_ids: Vec<SourceId>,
    pub invoices: Vec<SalesInvoice>,
    pub quotes: Vec<Quotation>,
}

pub type VatTypes<'a> = HashMap<i64, &'a VatType>;

pub fn external_id(kind: DocumentKind, id: i64) -> String {
    format!("{}-{id}", kind.as_str())
}

pub fn kind_of(external_id: &str) -> Option<DocumentKind> {
    DocumentKind::parse(external_id.rsplit_once('-')?.0)
}

fn filled(value: &Option<String>) -> Option<String> {
    value.clone().filter(|text| !text.trim().is_empty())
}

pub fn map_contact(contact: &Contact) -> Option<ImportClient> {
    if contact.is_supplier == Some(true) {
        return None;
    }
    let person = contact.is_individual == Some(true);
    let (first, second) = if person {
        (&contact.contact_person_name, &contact.company_name)
    } else {
        (&contact.company_name, &contact.contact_person_name)
    };
    Some(ImportClient {
        external_id: contact.id.to_string(),
        kind: if person { "person" } else { "company" }.into(),
        name: filled(first).or_else(|| filled(second)).unwrap_or_default(),
        email: contact.contact_person_email_address.clone(),
        phone: contact.phone.clone(),
        vat_number: contact.vat_number.clone(),
        coc_number: contact.kvk_number.clone(),
        address: AddressInput {
            street: contact.address.clone(),
            postal_code: contact.zipcode.clone(),
            city: contact.city.clone(),
            country_code: contact.country_code.as_deref().map(str::to_uppercase),
        },
        payment_term_days: None,
        document_locale: None,
    })
}

pub fn line_description(line: &InvoiceLine) -> String {
    let base = line.description.clone().unwrap_or_default();
    let text = match line.extended_description.as_deref() {
        Some(extra) if !extra.is_empty() => format!("{base}\n{extra}"),
        _ => base,
    };
    text.chars().take(MAX_LINE_DESCRIPTION_CHARS).collect()
}

pub fn line_vat(line: &InvoiceLine, types: &VatTypes<'_>) -> Option<LineVat> {
    let rate = match line.vat_type_id.and_then(|id| types.get(&id)) {
        Some(vat_type) => vat_rate(
            vat_type.name.as_deref().unwrap_or_default(),
            vat_type.value.as_deref(),
        ),
        None => fallback_rate(line.vat_rate.as_deref()),
    }?;
    Some(LineVat {
        category: rate.category().code().into(),
        basis_points: rate.basis_points(),
    })
}

fn base(
    kind: DocumentKind,
    id: i64,
    number: &Option<String>,
    date: &Option<String>,
) -> ImportDocument {
    ImportDocument {
        external_id: external_id(kind, id),
        kind,
        number: number.clone().unwrap_or_default(),
        client_external_id: String::new(),
        issue_date: date.clone().unwrap_or_default(),
        due_date: None,
        valid_until: None,
        source_status: None,
        locale: None,
        notes: None,
        lines: Vec::new(),
        source_totals: None,
        source_paid: None,
    }
}

fn with_lines(
    mut document: ImportDocument,
    lines: &[InvoiceLine],
    types: &VatTypes<'_>,
    mut errors: Vec<ImportError>,
) -> Result<ImportDocument, Vec<ImportError>> {
    for line in lines {
        match line_vat(line, types) {
            Some(vat) => document.lines.push(ImportLine {
                description: line_description(line),
                quantity: line.quantity.clone().unwrap_or_default(),
                unit: Some(DEFAULT_UNIT.into()),
                unit_price: line.price_per_unit.clone().unwrap_or_default(),
                vat,
            }),
            None => errors.push(document_error(&document, "line.vat", INVALID_RATE)),
        }
    }
    if errors.is_empty() {
        Ok(document)
    } else {
        Err(errors)
    }
}

fn document_error(document: &ImportDocument, field: &str, code: Code) -> ImportError {
    ImportError::new(RecordKind::Document, &document.external_id, field, code)
}

fn totals(invoice: &SalesInvoice) -> Option<SourceTotals> {
    Some(SourceTotals {
        tax_exclusive: invoice.price_without_vat.clone()?,
        vat_total: invoice.vat_amount.clone()?,
        payable: invoice.price_with_vat.clone()?,
    })
}

pub fn source_paid(document: &ImportDocument, status: Option<&str>) -> Option<String> {
    let payable = document
        .source_totals
        .as_ref()
        .filter(|_| document.kind == DocumentKind::Invoice)
        .map(|totals| totals.payable.clone());
    match status {
        Some(PAID) => payable,
        Some(UNPAID) => payable.map(|_| "0".into()),
        _ => None,
    }
}

pub fn map_invoice(
    invoice: &SalesInvoice,
    credits: &HashSet<i64>,
    types: &VatTypes<'_>,
) -> Result<ImportDocument, Vec<ImportError>> {
    let kind = if credits.contains(&invoice.id) {
        DocumentKind::CreditNote
    } else {
        DocumentKind::Invoice
    };
    let mut document = base(kind, invoice.id, &invoice.invoice_number, &invoice.date);
    document.client_external_id = invoice
        .contact_id
        .map(|id| id.to_string())
        .unwrap_or_default();
    document.due_date = invoice.due_date.clone();
    document.source_status = invoice.payment_status.clone().or(invoice.status.clone());
    document.notes = invoice.description.clone();
    document.source_totals = totals(invoice);
    document.source_paid = source_paid(&document, invoice.payment_status.as_deref());
    let euro = invoice
        .currency
        .as_deref()
        .is_none_or(|currency| currency.eq_ignore_ascii_case(EURO));
    let mut errors = Vec::new();
    if !euro {
        errors.push(document_error(&document, "currency", UNSUPPORTED_CURRENCY));
    }
    with_lines(document, &invoice.invoice_lines, types, errors)
}

pub fn map_quote(
    quote: &Quotation,
    types: &VatTypes<'_>,
) -> Result<ImportDocument, Vec<ImportError>> {
    let mut document = base(
        DocumentKind::Quote,
        quote.id,
        &quote.invoice_number,
        &quote.date,
    );
    document.client_external_id = quote
        .contact_id
        .map(|id| id.to_string())
        .unwrap_or_default();
    document.source_status = quote.status.clone();
    with_lines(document, &quote.invoice_lines, types, Vec::new())
}

fn is_draft(status: &Option<String>) -> bool {
    status.as_deref() == Some(DRAFT_STATUS)
}

struct Collected {
    documents: Vec<ImportDocument>,
    errors: Vec<ImportError>,
    drafts: usize,
}

impl Collected {
    fn add(
        &mut self,
        status: &Option<String>,
        map: impl FnOnce() -> Result<ImportDocument, Vec<ImportError>>,
    ) {
        if is_draft(status) {
            self.drafts += 1;
            return;
        }
        match map() {
            Ok(document) => self.documents.push(document),
            Err(errors) => self.errors.extend(errors),
        }
    }

    fn count(&self, kind: DocumentKind) -> usize {
        self.documents.iter().filter(|d| d.kind == kind).count()
    }
}

pub fn map_batch(source: &Source) -> (ImportBatch, AdapterSummary, Vec<ImportError>) {
    let types: VatTypes<'_> = source.vat_types.iter().map(|t| (t.id, t)).collect();
    let credits: HashSet<i64> = source.credit_ids.iter().map(|c| c.id).collect();
    let clients: Vec<ImportClient> = source.contacts.iter().filter_map(map_contact).collect();
    let mut collected = Collected {
        documents: Vec::new(),
        errors: Vec::new(),
        drafts: 0,
    };
    for invoice in &source.invoices {
        collected.add(&invoice.status, || map_invoice(invoice, &credits, &types));
    }
    for quote in &source.quotes {
        collected.add(&quote.status, || map_quote(quote, &types));
    }
    let summary = AdapterSummary {
        contacts: clients.len(),
        invoices: collected.count(DocumentKind::Invoice),
        credit_notes: collected.count(DocumentKind::CreditNote),
        quotes: collected.count(DocumentKind::Quote),
        skipped_drafts: collected.drafts,
        skipped_suppliers: source.contacts.len() - clients.len(),
    };
    let batch = ImportBatch {
        clients,
        documents: collected.documents,
    };
    (batch, summary, collected.errors)
}

#[cfg(test)]
#[path = "map_tests.rs"]
mod tests;
