use std::collections::{HashMap, HashSet};

use clients::AddressInput;
use documents::LineVat;
use importer::batch::DEFAULT_UNIT;
use importer::{
    ImportBatch, ImportClient, ImportDocument, ImportError, ImportLine, RecordKind, SourceTotals,
};
use kernel::Code;
use numbering::Kind;

use crate::fetch::AdapterSummary;
use crate::model::{Contact, InvoiceLine, Quotation, SalesInvoice, SourceId, VatType};
use crate::vat::{fallback_rate, vat_rate};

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

pub fn external_id(kind: Kind, id: i64) -> String {
    format!("{}-{id}", kind.as_str())
}

pub fn kind_of(external_id: &str) -> Option<Kind> {
    Kind::parse(external_id.rsplit_once('-')?.0).ok()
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

fn base(kind: Kind, id: i64, number: &Option<String>, date: &Option<String>) -> ImportDocument {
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

pub fn map_invoice(
    invoice: &SalesInvoice,
    credits: &HashSet<i64>,
    types: &VatTypes<'_>,
) -> Result<ImportDocument, Vec<ImportError>> {
    let kind = if credits.contains(&invoice.id) {
        Kind::CreditNote
    } else {
        Kind::Invoice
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
    let mut document = base(Kind::Quote, quote.id, &quote.invoice_number, &quote.date);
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

    fn count(&self, kind: Kind) -> usize {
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
        invoices: collected.count(Kind::Invoice),
        credit_notes: collected.count(Kind::CreditNote),
        quotes: collected.count(Kind::Quote),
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
mod tests {
    use super::*;

    fn s(text: &str) -> Option<String> {
        Some(text.into())
    }

    fn company() -> Contact {
        Contact {
            id: 7,
            is_individual: Some(false),
            is_supplier: Some(false),
            company_name: s("Voorbeeld BV"),
            contact_person_name: s("Test Contact"),
            contact_person_email_address: s("info@example.test"),
            address: s("Teststraat 1"),
            zipcode: s("1234 AB"),
            city: s("Teststad"),
            country_code: s("nl"),
            phone: s("+31 20 000 0000"),
            vat_number: s("NL000099998B57"),
            kvk_number: s("00000001"),
        }
    }

    fn line(vat_type_id: Option<i64>, vat_rate: &str) -> InvoiceLine {
        InvoiceLine {
            description: s("Werk"),
            extended_description: None,
            price_per_unit: s("50.0"),
            quantity: s("2.0"),
            vat_rate: s(vat_rate),
            vat_type_id,
        }
    }

    fn vat_type(id: i64, name: &str, value: &str) -> VatType {
        VatType {
            id,
            name: s(name),
            value: s(value),
        }
    }

    fn invoice(id: i64) -> SalesInvoice {
        SalesInvoice {
            id,
            invoice_number: s("2026-0001"),
            date: s("2026-01-05"),
            due_date: s("2026-02-04"),
            status: s("published"),
            payment_status: s("paid"),
            currency: s("eur"),
            contact_id: Some(7),
            description: s("Notities"),
            price_without_vat: s("100.0"),
            vat_amount: s("21.0"),
            price_with_vat: s("121.0"),
            invoice_lines: vec![line(Some(1), "0.21")],
        }
    }

    fn table(types: &[VatType]) -> VatTypes<'_> {
        types.iter().map(|t| (t.id, t)).collect()
    }

    #[test]
    fn e3_companies_and_persons_map_to_clients() {
        let client = map_contact(&company()).unwrap();
        assert_eq!(client.external_id, "7");
        assert_eq!(
            (client.kind.as_str(), client.name.as_str()),
            ("company", "Voorbeeld BV")
        );
        assert_eq!(client.email, s("info@example.test"));
        assert_eq!(client.phone, s("+31 20 000 0000"));
        assert_eq!(client.vat_number, s("NL000099998B57"));
        assert_eq!(client.coc_number, s("00000001"));
        let address = AddressInput {
            street: s("Teststraat 1"),
            postal_code: s("1234 AB"),
            city: s("Teststad"),
            country_code: s("NL"),
        };
        assert_eq!(client.address, address);
        assert_eq!(
            (client.payment_term_days, client.document_locale),
            (None, None)
        );
        let person = Contact {
            is_individual: Some(true),
            ..company()
        };
        let mapped = map_contact(&person).unwrap();
        assert_eq!(
            (mapped.kind.as_str(), mapped.name.as_str()),
            ("person", "Test Contact")
        );
    }

    #[test]
    fn e3_names_fall_back_and_suppliers_are_skipped() {
        let nameless = Contact {
            company_name: s(" "),
            ..company()
        };
        assert_eq!(map_contact(&nameless).unwrap().name, "Test Contact");
        let person = Contact {
            is_individual: Some(true),
            contact_person_name: None,
            ..company()
        };
        assert_eq!(map_contact(&person).unwrap().name, "Voorbeeld BV");
        let unknown = Contact {
            is_individual: None,
            is_supplier: None,
            ..company()
        };
        assert_eq!(map_contact(&unknown).unwrap().kind, "company");
        let supplier = Contact {
            is_supplier: Some(true),
            ..company()
        };
        assert_eq!(map_contact(&supplier), None);
    }

    #[test]
    fn e5_descriptions_append_the_extended_text_and_are_cut() {
        let mut found = line(None, "0.21");
        assert_eq!(line_description(&found), "Werk");
        found.extended_description = s("");
        assert_eq!(line_description(&found), "Werk");
        found.extended_description = s("Meer");
        assert_eq!(line_description(&found), "Werk\nMeer");
        found.description = None;
        assert_eq!(line_description(&found), "\nMeer");
        found.extended_description = Some("é".repeat(2500));
        assert_eq!(line_description(&found).chars().count(), 2000);
    }

    #[test]
    fn e4_lines_use_known_types_or_their_own_rate() {
        let types = [vat_type(1, "vat_reverse_charged", "0.0")];
        let known = table(&types);
        let vat = line_vat(&line(Some(1), "0.21"), &known).unwrap();
        assert_eq!((vat.category.as_str(), vat.basis_points), ("AE", 0));
        let vat = line_vat(&line(Some(9), "0.21"), &known).unwrap();
        assert_eq!((vat.category.as_str(), vat.basis_points), ("S", 2100));
        let vat = line_vat(&line(None, "0"), &known).unwrap();
        assert_eq!((vat.category.as_str(), vat.basis_points), ("Z", 0));
        assert_eq!(line_vat(&line(None, "x"), &known), None);
        let nameless = [VatType {
            id: 1,
            name: None,
            value: s("0.21"),
        }];
        assert_eq!(line_vat(&line(Some(1), "0.21"), &table(&nameless)), None);
    }

    #[test]
    fn e5_invoices_map_every_field() {
        let types = [vat_type(1, "vat_high", "0.21")];
        let document = map_invoice(&invoice(5), &HashSet::new(), &table(&types)).unwrap();
        assert_eq!(document.external_id, "invoice-5");
        assert_eq!(
            (document.kind, document.number.as_str()),
            (Kind::Invoice, "2026-0001")
        );
        assert_eq!(document.client_external_id, "7");
        assert_eq!(document.issue_date, "2026-01-05");
        assert_eq!(document.due_date, s("2026-02-04"));
        assert_eq!(document.valid_until, None);
        assert_eq!(document.source_status, s("paid"));
        assert_eq!((document.notes, document.locale), (s("Notities"), None));
        let totals = SourceTotals {
            tax_exclusive: "100.0".into(),
            vat_total: "21.0".into(),
            payable: "121.0".into(),
        };
        assert_eq!(document.source_totals, Some(totals));
        let expected = ImportLine {
            description: "Werk".into(),
            quantity: "2.0".into(),
            unit: s("piece"),
            unit_price: "50.0".into(),
            vat: LineVat {
                category: "S".into(),
                basis_points: 2100,
            },
        };
        assert_eq!(document.lines, vec![expected]);
    }

    #[test]
    fn e5_credits_statuses_totals_and_currency() {
        let types = [vat_type(1, "vat_high", "0.21")];
        let credits = HashSet::from([5]);
        let mut source = invoice(5);
        source.payment_status = None;
        source.price_with_vat = None;
        source.contact_id = None;
        source.currency = None;
        let document = map_invoice(&source, &credits, &table(&types)).unwrap();
        assert_eq!(
            (document.kind, document.external_id.as_str()),
            (Kind::CreditNote, "credit_note-5")
        );
        assert_eq!(document.source_status, s("published"));
        assert_eq!(
            (document.source_totals, document.client_external_id),
            (None, String::new())
        );
        source.currency = s("EUR");
        assert!(map_invoice(&source, &credits, &table(&types)).is_ok());
        source.currency = s("usd");
        source.invoice_lines.push(line(Some(9), "abc"));
        let errors = map_invoice(&source, &credits, &table(&types)).unwrap_err();
        let error = |field: &str, code: Code| {
            ImportError::new(RecordKind::Document, "credit_note-5", field, code)
        };
        let expected = vec![
            error("currency", UNSUPPORTED_CURRENCY),
            error("line.vat", INVALID_RATE),
        ];
        assert_eq!(errors, expected);
        assert_eq!(
            (UNSUPPORTED_CURRENCY.as_str(), INVALID_RATE.as_str()),
            ("unsupported_currency", "invalid_rate")
        );
    }
}
