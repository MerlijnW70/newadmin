use einvoice::totals::{UBL_FRACTION, UBL_SIGN};
use kernel::Code;
use kernel::codes::XML_TOO_DEEP;
use kernel::date::Date;
use kernel::money::Cents;
use kernel::xml_path::{MAX_XML_DEPTH, MAX_XML_ELEMENTS, XmlPath};
use quick_xml::NsReader;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::ResolveResult;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::ubl_text::{attribute, first, reference};
pub use crate::ubl_text::{has_doctype, is_decimal};

pub const MAX_BYTES: usize = 10 * 1024 * 1024;
pub const XML_DOCTYPE: Code = Code::new("inbox_xml_doctype");
pub const TOO_LARGE: Code = Code::new("inbox_too_large");
pub const XML_INVALID: Code = Code::new("inbox_xml_invalid");
pub const UNSUPPORTED_DOCUMENT: Code = Code::new("inbox_unsupported_document");
pub const FIELD_MISSING: Code = Code::new("inbox_field_missing");
pub const FIELD_INVALID: Code = Code::new("inbox_field_invalid");
pub const AMOUNT_INVALID: Code = Code::new("inbox_amount_invalid");
pub const INVOICE: &str = "invoice";
pub const CREDIT_NOTE: &str = "credit_note";
pub const INVOICE_NAMESPACE: &str = "urn:oasis:names:specification:ubl:schema:xsd:Invoice-2";
pub const CREDIT_NOTE_NAMESPACE: &str = "urn:oasis:names:specification:ubl:schema:xsd:CreditNote-2";

const SUPPLIER: &str = "AccountingSupplierParty/Party";
const SUPPLIER_ENDPOINT: &str = "AccountingSupplierParty/Party/EndpointID";
const CUSTOMER_ENDPOINT: &str = "AccountingCustomerParty/Party/EndpointID";
const TAX_AMOUNT: &str = "TaxTotal/TaxAmount";
const TOTALS: [&str; 4] = [
    "LegalMonetaryTotal/LineExtensionAmount",
    "LegalMonetaryTotal/TaxExclusiveAmount",
    "LegalMonetaryTotal/TaxInclusiveAmount",
    "LegalMonetaryTotal/PayableAmount",
];

pub type Endpoint = (String, String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Supplier {
    pub name: String,
    pub vat: Option<String>,
    pub coc: Option<String>,
    pub endpoint: Endpoint,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ReadLine {
    pub description: String,
    pub quantity: String,
    pub line_extension_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadDocument {
    pub kind: &'static str,
    pub number: String,
    pub issue_date: String,
    pub due_date: Option<String>,
    pub currency: String,
    pub supplier: Supplier,
    pub customer_endpoint: Endpoint,
    pub buyer_reference: Option<String>,
    pub payee_iban: Option<String>,
    pub lines: Vec<ReadLine>,
    pub line_extension_cents: i64,
    pub tax_exclusive_cents: i64,
    pub tax_cents: i64,
    pub tax_inclusive_cents: i64,
    pub payable_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadError {
    pub code: Code,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadFailure {
    pub error: ReadError,
    pub customer_endpoint: Option<Endpoint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Root {
    kind: &'static str,
    name: &'static str,
    namespace: &'static str,
    line: &'static str,
    quantity: &'static str,
}

const ROOTS: [Root; 2] = [
    Root {
        kind: INVOICE,
        name: "Invoice",
        namespace: INVOICE_NAMESPACE,
        line: "InvoiceLine",
        quantity: "InvoicedQuantity",
    },
    Root {
        kind: CREDIT_NOTE,
        name: "CreditNote",
        namespace: CREDIT_NOTE_NAMESPACE,
        line: "CreditNoteLine",
        quantity: "CreditedQuantity",
    },
];

#[derive(Debug, Default)]
struct LineDraft {
    description: Option<String>,
    quantity: Option<String>,
    cents: Option<i64>,
}

#[derive(Debug, Default)]
struct Draft {
    number: Option<String>,
    issue_date: Option<String>,
    due_date: Option<String>,
    currency: Option<String>,
    buyer_reference: Option<String>,
    payee_iban: Option<String>,
    supplier_name: Option<String>,
    supplier_vat: Option<String>,
    supplier_coc: Option<String>,
    tax_company: Option<String>,
    tax_scheme: Option<String>,
    supplier_endpoint: Option<Endpoint>,
    customer_endpoint: Option<Endpoint>,
    tax_cents: Option<i64>,
    totals: [Option<i64>; 4],
    line: LineDraft,
    lines: Vec<ReadLine>,
}

#[derive(Debug)]
struct Parser {
    root: Option<Root>,
    path: XmlPath,
    elements: usize,
    text: String,
    attribute: Option<String>,
    draft: Draft,
}

fn error(code: Code) -> ReadError {
    ReadError { code, detail: None }
}

fn detailed(code: Code, path: String) -> ReadError {
    ReadError {
        code,
        detail: Some(path),
    }
}

impl Parser {
    fn new() -> Parser {
        Parser {
            root: None,
            path: XmlPath::new(MAX_XML_DEPTH),
            elements: 0,
            text: String::new(),
            attribute: None,
            draft: Draft::default(),
        }
    }

    fn root(&self) -> Result<Root, ReadError> {
        self.root.ok_or_else(|| error(XML_INVALID))
    }

    fn at(&self, path: &str) -> Result<String, ReadError> {
        Ok(format!("{}/{path}", self.root()?.name))
    }

    fn value(&self) -> Option<String> {
        let text = self.text.trim();
        (!text.is_empty()).then(|| text.to_string())
    }

    fn amount(&self, path: &str) -> Result<i64, ReadError> {
        let cents = Cents::parse(self.text.trim(), UBL_FRACTION, UBL_SIGN);
        cents.ok_or_else(|| detailed(AMOUNT_INVALID, path.to_string()))
    }

    fn checked(&self, path: &str, valid: fn(&str) -> bool) -> Result<Option<String>, ReadError> {
        match self.value() {
            Some(value) if !valid(&value) => Err(detailed(FIELD_INVALID, self.at(path)?)),
            value => Ok(value),
        }
    }

    fn open(
        &mut self,
        resolved: &ResolveResult<'_>,
        start: &BytesStart<'_>,
    ) -> Result<(), ReadError> {
        let local = start.local_name().as_ref().to_string();
        self.elements += 1;
        if self.elements > MAX_XML_ELEMENTS {
            return Err(error(XML_TOO_DEEP));
        }
        if self.path.depth() == 0 {
            if self.root.is_some() {
                return Err(error(XML_INVALID));
            }
            let namespace = match resolved {
                ResolveResult::Bound(namespace) => namespace.0,
                _ => "",
            };
            let root = ROOTS
                .iter()
                .find(|root| root.name == local && root.namespace == namespace);
            self.root = Some(*root.ok_or_else(|| error(UNSUPPORTED_DOCUMENT))?);
        }
        self.path.open(&local).map_err(|_| error(XML_TOO_DEEP))?;
        self.text.clear();
        self.attribute = match self.path.as_str() {
            SUPPLIER_ENDPOINT | CUSTOMER_ENDPOINT => attribute(start, "schemeID"),
            TAX_AMOUNT => attribute(start, "currencyID"),
            _ => None,
        };
        if self.path.as_str() == self.root()?.line {
            self.draft.line = LineDraft::default();
        }
        Ok(())
    }

    fn endpoint(&self, path: &str) -> Result<Endpoint, ReadError> {
        let Some(value) = self.value() else {
            return Err(detailed(FIELD_MISSING, self.at(path)?));
        };
        let Some(scheme) = self.attribute.clone() else {
            return Err(detailed(
                FIELD_MISSING,
                self.at(&format!("{path}/@schemeID"))?,
            ));
        };
        Ok((scheme, value))
    }

    fn header(&mut self, path: &str) -> Result<(), ReadError> {
        let value = self.value();
        match path {
            "ID" => first(&mut self.draft.number, value),
            "IssueDate" => {
                self.draft.issue_date = self.checked(path, |text| Date::parse(text).is_some())?
            }
            "DueDate" => {
                self.draft.due_date = self.checked(path, |text| Date::parse(text).is_some())?
            }
            "DocumentCurrencyCode" => self.draft.currency = value,
            "BuyerReference" => self.draft.buyer_reference = value,
            "PaymentMeans/PayeeFinancialAccount/ID" => first(&mut self.draft.payee_iban, value),
            SUPPLIER_ENDPOINT => self.draft.supplier_endpoint = Some(self.endpoint(path)?),
            CUSTOMER_ENDPOINT => self.draft.customer_endpoint = Some(self.endpoint(path)?),
            TAX_AMOUNT => {
                let amount = self.amount(&self.at(path)?)?;
                if self.draft.tax_cents.is_none() && self.attribute == self.draft.currency {
                    self.draft.tax_cents = Some(amount);
                }
            }
            _ => {}
        }
        if let Some(index) = TOTALS.iter().position(|total| *total == path) {
            let amount = self.amount(&self.at(path)?)?;
            if let Some(slot) = self.draft.totals.get_mut(index) {
                *slot = Some(amount);
            }
        }
        Ok(())
    }

    fn supplier(&mut self, path: &str) {
        let Some(relative) = path.strip_prefix(SUPPLIER) else {
            return;
        };
        let value = self.value();
        match relative {
            "/PartyLegalEntity/RegistrationName" => self.draft.supplier_name = value,
            "/PartyLegalEntity/CompanyID" => self.draft.supplier_coc = value,
            "/PartyTaxScheme/CompanyID" => self.draft.tax_company = value,
            "/PartyTaxScheme/TaxScheme/ID" => self.draft.tax_scheme = value,
            "/PartyTaxScheme" => {
                let company = self.draft.tax_company.take();
                if self.draft.tax_scheme.take().as_deref() == Some("VAT") {
                    first(&mut self.draft.supplier_vat, company);
                }
            }
            _ => {}
        }
    }

    fn line(&mut self, path: &str) -> Result<(), ReadError> {
        let root = self.root()?;
        let Some(relative) = path.strip_prefix(root.line) else {
            return Ok(());
        };
        let line = || format!("{}{relative}", root.line);
        match relative.strip_prefix('/') {
            Some("Item/Name") => self.draft.line.description = self.value(),
            Some("LineExtensionAmount") => {
                self.draft.line.cents = Some(self.amount(&self.at(&line())?)?);
            }
            Some(quantity) if quantity == root.quantity => {
                self.draft.line.quantity = self.checked(&line(), is_decimal)?;
            }
            None if relative.is_empty() => self.finish_line(root)?,
            _ => {}
        }
        Ok(())
    }

    fn finish_line(&mut self, root: Root) -> Result<(), ReadError> {
        let line = std::mem::take(&mut self.draft.line);
        let missing =
            |part: &str| detailed(FIELD_MISSING, format!("{}/{}/{part}", root.name, root.line));
        self.draft.lines.push(ReadLine {
            description: line.description.ok_or_else(|| missing("Item/Name"))?,
            quantity: line.quantity.ok_or_else(|| missing(root.quantity))?,
            line_extension_cents: line.cents.ok_or_else(|| missing("LineExtensionAmount"))?,
        });
        Ok(())
    }

    fn fields(&mut self, path: &str) -> Result<(), ReadError> {
        self.header(path)?;
        self.supplier(path);
        self.line(path)
    }

    fn close(&mut self) -> Result<(), ReadError> {
        let mut path = std::mem::replace(&mut self.path, XmlPath::new(0));
        let read = self.fields(path.as_str());
        path.close();
        self.path = path;
        self.text.clear();
        read
    }

    fn run(&mut self, xml: &str) -> Result<(), ReadError> {
        let mut reader = NsReader::from_str(xml);
        loop {
            let (resolved, event) = reader
                .read_resolved_event()
                .map_err(|_| error(XML_INVALID))?;
            match event {
                Event::Start(start) => self.open(&resolved, &start)?,
                Event::Empty(start) => {
                    self.open(&resolved, &start)?;
                    self.close()?;
                }
                Event::End(_) => self.close()?,
                Event::Text(text) => self.text.push_str(&text.xml10_content()),
                Event::CData(data) => self.text.push_str(&data.xml10_content()),
                Event::GeneralRef(general) => {
                    let resolved = reference(&general).ok_or_else(|| error(XML_INVALID))?;
                    self.text.push_str(&resolved);
                }
                Event::Eof => break,
                _ => {}
            }
        }
        if self.root.is_none() || self.path.depth() != 0 {
            return Err(error(XML_INVALID));
        }
        Ok(())
    }

    fn finish(self) -> Result<ReadDocument, ReadError> {
        let root = self.root()?;
        let draft = self.draft;
        let missing = |path: &str| detailed(FIELD_MISSING, format!("{}/{path}", root.name));
        let [line_total, exclusive, inclusive, payable] = draft.totals;
        let [line_path, exclusive_path, inclusive_path, payable_path] = TOTALS;
        let total = |value: Option<i64>, path: &str| value.ok_or_else(|| missing(path));
        if draft.lines.is_empty() {
            return Err(missing(root.line));
        }
        Ok(ReadDocument {
            kind: root.kind,
            number: draft.number.ok_or_else(|| missing("ID"))?,
            issue_date: draft.issue_date.ok_or_else(|| missing("IssueDate"))?,
            due_date: draft.due_date,
            currency: draft
                .currency
                .ok_or_else(|| missing("DocumentCurrencyCode"))?,
            supplier: Supplier {
                name: draft.supplier_name.ok_or_else(|| {
                    missing("AccountingSupplierParty/Party/PartyLegalEntity/RegistrationName")
                })?,
                vat: draft.supplier_vat,
                coc: draft.supplier_coc,
                endpoint: draft
                    .supplier_endpoint
                    .ok_or_else(|| missing(SUPPLIER_ENDPOINT))?,
            },
            customer_endpoint: draft
                .customer_endpoint
                .ok_or_else(|| missing(CUSTOMER_ENDPOINT))?,
            buyer_reference: draft.buyer_reference,
            payee_iban: draft.payee_iban,
            lines: draft.lines,
            line_extension_cents: total(line_total, line_path)?,
            tax_exclusive_cents: total(exclusive, exclusive_path)?,
            tax_cents: draft.tax_cents.ok_or_else(|| missing(TAX_AMOUNT))?,
            tax_inclusive_cents: total(inclusive, inclusive_path)?,
            payable_cents: total(payable, payable_path)?,
        })
    }
}

fn screen(xml: &str) -> Result<&str, ReadError> {
    if xml.len() > MAX_BYTES {
        return Err(error(TOO_LARGE));
    }
    if has_doctype(xml) {
        return Err(error(XML_DOCTYPE));
    }
    if xml.contains('\0') {
        return Err(error(XML_INVALID));
    }
    Ok(xml.strip_prefix('\u{feff}').unwrap_or(xml))
}

pub fn read_document(xml: &str) -> Result<ReadDocument, ReadFailure> {
    let mut parser = Parser::new();
    let read = screen(xml).and_then(|xml| parser.run(xml));
    match read {
        Ok(()) => {
            let endpoint = parser.draft.customer_endpoint.clone();
            parser.finish().map_err(|error| ReadFailure {
                error,
                customer_endpoint: endpoint,
            })
        }
        Err(error) => Err(ReadFailure {
            error,
            customer_endpoint: parser.draft.customer_endpoint,
        }),
    }
}
