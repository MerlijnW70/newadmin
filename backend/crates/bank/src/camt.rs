use kernel::money::{Cents, Fraction, MAX_AMOUNT_CENTS, Sign};
use kernel::xml_path::{MAX_XML_DEPTH, MAX_XML_ELEMENTS, XmlPath};
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::name::ResolveResult;
use quick_xml::{NsReader, XmlVersion};

use crate::camt_fields::{
    BalanceDraft, EntryDraft, MAX_NAME_CHARS, MAX_REF_CHARS, StatementDraft, TxDraft, clean, day,
};
use crate::model::{CamtError, ParsedStatement, invalid};

pub const MAX_FILE_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 20_000;
pub const NAMESPACE_PREFIX: &str = "urn:iso:std:iso:20022:tech:xsd:camt.053.001.";
pub const MIN_VERSION: u8 = 2;
pub const MAX_VERSION: u8 = 13;
pub const EUR: &str = "EUR";

const STATEMENT: &str = "BkToCstmrStmt/Stmt";
const STATEMENT_PREFIX: &str = "BkToCstmrStmt/Stmt/";
const AMOUNT_PATHS: [&str; 4] = [
    "Bal/Amt",
    "Ntry/Amt",
    "Ntry/NtryDtls/TxDtls/Amt",
    "Ntry/NtryDtls/TxDtls/AmtDtls/TxAmt/Amt",
];

pub fn supported_namespace(namespace: &str) -> bool {
    let version = namespace.strip_prefix(NAMESPACE_PREFIX);
    let version = version.filter(|version| version.len() == 2);
    let version = version.and_then(|version| version.parse::<u8>().ok());
    version.is_some_and(|version| (MIN_VERSION..=MAX_VERSION).contains(&version))
}

#[derive(Debug)]
struct Parser {
    rooted: bool,
    path: XmlPath,
    elements: usize,
    text: String,
    entries: usize,
    statements: Vec<ParsedStatement>,
    statement: Option<StatementDraft>,
    balance: Option<BalanceDraft>,
    entry: Option<EntryDraft>,
    tx: Option<TxDraft>,
}

fn currency(start: &BytesStart<'_>) -> Result<(), CamtError> {
    let attribute = start.try_get_attribute("Ccy").ok().flatten();
    let attribute = attribute.ok_or_else(|| invalid("Amt/@Ccy"))?;
    let value = attribute.normalized_value(XmlVersion::Implicit1_0);
    let value = value.map_err(|_| invalid("Amt/@Ccy"))?;
    match value.trim() {
        EUR => Ok(()),
        other => Err(CamtError::UnsupportedCurrency(other.to_string())),
    }
}

fn scoped(path: &XmlPath) -> &str {
    path.as_str()
        .strip_prefix(STATEMENT_PREFIX)
        .unwrap_or_default()
}

fn is_statement(path: &XmlPath) -> bool {
    path.as_str() == STATEMENT
}

fn reference(general: &BytesRef<'_>) -> Option<String> {
    if general.is_char_ref() {
        let resolved = general.resolve_char_ref().ok().flatten();
        return resolved.map(String::from);
    }
    quick_xml::escape::resolve_predefined_entity(general).map(String::from)
}

impl Parser {
    fn new() -> Parser {
        Parser {
            rooted: false,
            path: XmlPath::new(MAX_XML_DEPTH),
            elements: 0,
            text: String::new(),
            entries: 0,
            statements: Vec::new(),
            statement: None,
            balance: None,
            entry: None,
            tx: None,
        }
    }

    fn element(&self) -> String {
        match self.path.as_str().rsplit('/').next() {
            Some(last) if self.path.depth() > 1 => last.to_string(),
            _ => "Document".into(),
        }
    }

    fn start(
        &mut self,
        resolved: &ResolveResult<'_>,
        start: &BytesStart<'_>,
    ) -> Result<(), CamtError> {
        self.elements += 1;
        if self.elements > MAX_XML_ELEMENTS {
            return Err(CamtError::XmlTooDeep);
        }
        let local = start.local_name().as_ref().to_string();
        if self.path.depth() == 0 {
            let namespace = match resolved {
                ResolveResult::Bound(namespace) => namespace.0,
                _ => "",
            };
            if self.rooted || local != "Document" || !supported_namespace(namespace) {
                return Err(invalid("Document"));
            }
            self.rooted = true;
        }
        self.open(start, &local)
    }

    fn open(&mut self, start: &BytesStart<'_>, local: &str) -> Result<(), CamtError> {
        self.path.open(local).map_err(|_| CamtError::XmlTooDeep)?;
        self.text.clear();
        let in_statement = self.statement.is_some();
        let path = scoped(&self.path);
        match path {
            "" if is_statement(&self.path) => self.statement = Some(StatementDraft::default()),
            "Bal" if in_statement => self.balance = Some(BalanceDraft::default()),
            "Ntry" if in_statement => {
                self.entries += 1;
                if self.entries > MAX_ENTRIES {
                    return Err(CamtError::FileTooLarge);
                }
                self.entry = Some(EntryDraft::default());
            }
            "Ntry/NtryDtls/TxDtls" => self.tx = Some(TxDraft::default()),
            _ => {}
        }
        if in_statement && AMOUNT_PATHS.contains(&path) {
            currency(start)?;
        }
        Ok(())
    }

    fn amount(&self, path: &str) -> Result<Option<i64>, CamtError> {
        let text = self.text.trim();
        let cents = Cents::parse_max(text, Fraction::UpTo2, Sign::Unsigned, MAX_AMOUNT_CENTS);
        cents.map(Some).ok_or_else(|| invalid(path))
    }

    fn text(&self, max: usize) -> Option<String> {
        clean(&self.text, max)
    }

    fn statement_value(&mut self, path: &str) -> Result<(), CamtError> {
        let Some(statement) = self.statement.as_mut() else {
            return Ok(());
        };
        let text = self.text.trim();
        match path {
            "Id" => {
                let valid = (1..=MAX_REF_CHARS).contains(&text.chars().count());
                let value = valid.then(|| text.to_string());
                statement.statement_ref = Some(value.ok_or_else(|| invalid("Stmt/Id"))?);
            }
            "Acct/Id/IBAN" => statement.iban = Some(text.to_string()),
            "FrToDt/FrDtTm" => {
                statement.from_date = Some(day(text, true).ok_or_else(|| invalid(path))?)
            }
            "FrToDt/ToDtTm" => {
                statement.to_date = Some(day(text, true).ok_or_else(|| invalid(path))?)
            }
            _ => {}
        }
        Ok(())
    }

    fn balance_value(&mut self, path: &str) -> Result<(), CamtError> {
        let amount = if path == "Bal/Amt" {
            self.amount(path)?
        } else {
            None
        };
        let text = self.text(MAX_REF_CHARS);
        let Some(balance) = self.balance.as_mut() else {
            return Ok(());
        };
        match path {
            "Bal/Tp/CdOrPrtry/Cd" => balance.code = text,
            "Bal/Amt" => balance.cents = amount,
            "Bal/CdtDbtInd" => balance.indicator = text,
            _ => {}
        }
        Ok(())
    }

    fn entry_value(&mut self, path: &str) -> Result<(), CamtError> {
        let amount = if path == "Ntry/Amt" {
            self.amount(path)?
        } else {
            None
        };
        let text = self.text(MAX_REF_CHARS);
        let raw = self.text.clone();
        let Some(entry) = self.entry.as_mut() else {
            return Ok(());
        };
        let dated = |timed| day(&raw, timed).map(Some).ok_or_else(|| invalid(path));
        match path {
            "Ntry/Amt" => entry.cents = amount,
            "Ntry/CdtDbtInd" => entry.indicator = text,
            "Ntry/BookgDt/Dt" => entry.booking_date = dated(false)?,
            "Ntry/BookgDt/DtTm" => entry.booking_date = dated(true)?,
            "Ntry/ValDt/Dt" => entry.value_date = dated(false)?,
            "Ntry/ValDt/DtTm" => entry.value_date = dated(true)?,
            "Ntry/AcctSvcrRef" => entry.bank_ref = text,
            _ => {}
        }
        Ok(())
    }

    fn tx_value(&mut self, path: &str) -> Result<(), CamtError> {
        let Some(relative) = path.strip_prefix("Ntry/NtryDtls/TxDtls/") else {
            return Ok(());
        };
        let amounts = ["Amt", "AmtDtls/TxAmt/Amt"];
        let amount = if amounts.contains(&relative) {
            self.amount(path)?
        } else {
            None
        };
        let reference = self.text(MAX_REF_CHARS);
        let name = self.text(MAX_NAME_CHARS);
        let raw = self.text.clone();
        let Some(tx) = self.tx.as_mut() else {
            return Ok(());
        };
        match relative {
            "Amt" => tx.amount = amount,
            "AmtDtls/TxAmt/Amt" => tx.tx_amount = amount,
            "CdtDbtInd" => tx.indicator = reference,
            "Refs/EndToEndId" => tx.end_to_end_id = reference,
            "Refs/AcctSvcrRef" => tx.bank_ref = reference,
            "RmtInf/Ustrd" => tx.unstructured.push(raw),
            "RmtInf/Strd/CdtrRefInf/Ref" => {
                tx.structured_ref = tx.structured_ref.take().or(reference);
            }
            "RltdPties/Dbtr/Nm" | "RltdPties/Dbtr/Pty/Nm" => tx.debtor_name = name,
            "RltdPties/DbtrAcct/Id/IBAN" => tx.debtor_iban = reference,
            "RltdPties/Cdtr/Nm" | "RltdPties/Cdtr/Pty/Nm" => tx.creditor_name = name,
            "RltdPties/CdtrAcct/Id/IBAN" => tx.creditor_iban = reference,
            _ => {}
        }
        Ok(())
    }

    fn close(&mut self) -> Result<(), CamtError> {
        let mut path = std::mem::replace(&mut self.path, XmlPath::new(0));
        let closed = self.values(&path);
        path.close();
        self.path = path;
        self.text.clear();
        closed
    }

    fn values(&mut self, element: &XmlPath) -> Result<(), CamtError> {
        let path = scoped(element);
        if self.statement.is_some() {
            self.statement_value(path)?;
            self.balance_value(path)?;
            self.entry_value(path)?;
            self.tx_value(path)?;
        }
        match path {
            "Ntry/NtryDtls/TxDtls" => {
                if let (Some(tx), Some(entry)) = (self.tx.take(), self.entry.as_mut()) {
                    entry.details.push(tx);
                }
            }
            "Ntry" => {
                if let (Some(entry), Some(statement)) = (self.entry.take(), self.statement.as_mut())
                {
                    entry.finish(statement)?;
                }
            }
            "Bal" => {
                if let (Some(balance), Some(statement)) =
                    (self.balance.take(), self.statement.as_mut())
                {
                    balance.finish(statement)?;
                }
            }
            "" if is_statement(element) => {
                if let Some(statement) = self.statement.take() {
                    self.statements.push(statement.finish()?);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn run(mut self, xml: &str) -> Result<Vec<ParsedStatement>, CamtError> {
        let mut reader = NsReader::from_str(xml);
        loop {
            let (resolved, event) = match reader.read_resolved_event() {
                Ok(read) => read,
                Err(_) => return Err(invalid(&self.element())),
            };
            match event {
                Event::Start(start) => self.start(&resolved, &start)?,
                Event::Empty(start) => {
                    self.start(&resolved, &start)?;
                    self.close()?;
                }
                Event::End(_) => self.close()?,
                Event::Text(text) => self.text.push_str(&text.xml10_content()),
                Event::CData(data) => self.text.push_str(&data.xml10_content()),
                Event::GeneralRef(general) => {
                    let resolved = reference(&general).ok_or_else(|| invalid(&self.element()))?;
                    self.text.push_str(&resolved);
                }
                Event::Eof => break,
                _ => {}
            }
        }
        if self.path.depth() != 0 {
            return Err(invalid(&self.element()));
        }
        if self.statements.is_empty() {
            return Err(invalid("Stmt"));
        }
        Ok(self.statements)
    }
}

pub fn parse_camt053(bytes: &[u8]) -> Result<Vec<ParsedStatement>, CamtError> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(CamtError::FileTooLarge);
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let xml = std::str::from_utf8(bytes).map_err(|_| invalid("Document"))?;
    Parser::new().run(xml)
}
