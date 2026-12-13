use kernel::iban::normalize_iban;
use kernel::money::MAX_AMOUNT_CENTS;
use numbering::parse_date;

use crate::model::{CamtError, ParsedStatement, ParsedTransaction, invalid};

pub const MAX_NAME_CHARS: usize = 140;
pub const MAX_REMITTANCE_CHARS: usize = 500;
pub const MAX_REF_CHARS: usize = 35;
pub const NOT_PROVIDED: &str = "NOTPROVIDED";
pub const CREDIT: &str = "CRDT";
pub const DEBIT: &str = "DBIT";
pub const OPENING: &str = "OPBD";
pub const PREVIOUS: &str = "PRCD";
pub const CLOSING: &str = "CLBD";

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

pub fn cents(text: &str) -> Option<i64> {
    let text = text.trim();
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) if digits(fraction) && fraction.len() <= 2 => (whole, fraction),
        Some(_) => return None,
        None => (text, "0"),
    };
    if !digits(whole) {
        return None;
    }
    let whole: i64 = whole.parse().ok()?;
    let fraction: i64 = format!("{fraction:0<2}").parse().ok()?;
    let cents = whole.checked_mul(100)?.checked_add(fraction)?;
    (cents <= MAX_AMOUNT_CENTS).then_some(cents)
}

pub fn signed(cents: i64, indicator: Option<&str>, element: &str) -> Result<i64, CamtError> {
    match indicator {
        Some(CREDIT) => Ok(cents),
        Some(DEBIT) => Ok(-cents),
        _ => Err(invalid(element)),
    }
}

pub fn day(text: &str, timed: bool) -> Option<String> {
    let text = text.trim();
    let date = if timed {
        text.split_once('T').map(|(date, _)| date)?
    } else {
        text
    };
    parse_date(date).map(|_| date.to_string())
}

pub fn clean(text: &str, max: usize) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.chars().take(max).collect())
}

pub fn remittance(parts: &[String]) -> Option<String> {
    let joined: Vec<&str> = parts
        .iter()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect();
    clean(&joined.join(" "), MAX_REMITTANCE_CHARS)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BalanceDraft {
    pub code: Option<String>,
    pub cents: Option<i64>,
    pub indicator: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TxDraft {
    pub tx_amount: Option<i64>,
    pub amount: Option<i64>,
    pub indicator: Option<String>,
    pub end_to_end_id: Option<String>,
    pub bank_ref: Option<String>,
    pub unstructured: Vec<String>,
    pub structured_ref: Option<String>,
    pub debtor_name: Option<String>,
    pub debtor_iban: Option<String>,
    pub creditor_name: Option<String>,
    pub creditor_iban: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntryDraft {
    pub cents: Option<i64>,
    pub indicator: Option<String>,
    pub booking_date: Option<String>,
    pub value_date: Option<String>,
    pub bank_ref: Option<String>,
    pub details: Vec<TxDraft>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatementDraft {
    pub statement_ref: Option<String>,
    pub iban: Option<String>,
    pub from_date: Option<String>,
    pub to_date: Option<String>,
    pub opening: Option<i64>,
    pub previous: Option<i64>,
    pub closing: Option<i64>,
    pub total: i64,
    pub transactions: Vec<ParsedTransaction>,
}

impl BalanceDraft {
    pub fn finish(self, statement: &mut StatementDraft) -> Result<(), CamtError> {
        let cents = self.cents.ok_or_else(|| invalid("Bal/Amt"))?;
        let amount = signed(cents, self.indicator.as_deref(), "Bal/CdtDbtInd")?;
        match self.code.as_deref() {
            Some(OPENING) => statement.opening = Some(amount),
            Some(PREVIOUS) => statement.previous = Some(amount),
            Some(CLOSING) => statement.closing = Some(amount),
            _ => {}
        }
        Ok(())
    }
}

fn transaction(
    entry: &EntryDraft,
    booking_date: &str,
    tx: TxDraft,
    amount: i64,
) -> ParsedTransaction {
    let (name, iban) = if amount > 0 {
        (tx.debtor_name, tx.debtor_iban)
    } else {
        (tx.creditor_name, tx.creditor_iban)
    };
    ParsedTransaction {
        booking_date: booking_date.to_string(),
        value_date: entry.value_date.clone(),
        amount,
        counterparty_name: name,
        counterparty_iban: iban.as_deref().and_then(normalize_iban),
        remittance: remittance(&tx.unstructured),
        structured_ref: tx.structured_ref,
        end_to_end_id: tx.end_to_end_id.filter(|id| id != NOT_PROVIDED),
        bank_ref: tx.bank_ref.or_else(|| entry.bank_ref.clone()),
    }
}

fn detail_amount(
    entry: &EntryDraft,
    tx: &TxDraft,
    fallback: Option<i64>,
) -> Result<i64, CamtError> {
    let indicator = tx.indicator.as_deref().or(entry.indicator.as_deref());
    match (tx.tx_amount.or(tx.amount), fallback) {
        (Some(0), _) => Err(invalid("TxDtls/Amt")),
        (Some(cents), _) => signed(cents, indicator, "TxDtls/CdtDbtInd"),
        (None, Some(amount)) => Ok(amount),
        (None, None) => Err(invalid("TxDtls/Amt")),
    }
}

impl EntryDraft {
    pub fn finish(mut self, statement: &mut StatementDraft) -> Result<(), CamtError> {
        let cents = self.cents.filter(|cents| *cents > 0);
        let cents = cents.ok_or_else(|| invalid("Ntry/Amt"))?;
        let amount = signed(cents, self.indicator.as_deref(), "Ntry/CdtDbtInd")?;
        let booking_date = self.booking_date.clone();
        let booking_date = booking_date.ok_or_else(|| invalid("Ntry/BookgDt"))?;
        let details = std::mem::take(&mut self.details);
        let fallback = (details.len() == 1).then_some(amount);
        let mut parts = Vec::new();
        for tx in details {
            let own = detail_amount(&self, &tx, fallback)?;
            parts.push((tx, own));
        }
        let sum: i64 = parts.iter().map(|(_, own)| own).sum();
        if !parts.is_empty() && sum != amount {
            let reference = self
                .bank_ref
                .clone()
                .unwrap_or_else(|| booking_date.clone());
            return Err(CamtError::InconsistentEntry(reference));
        }
        if parts.is_empty() {
            parts.push((TxDraft::default(), amount));
        }
        for (tx, own) in parts {
            let parsed = transaction(&self, &booking_date, tx, own);
            statement.transactions.push(parsed);
        }
        statement.total += amount;
        Ok(())
    }
}

impl StatementDraft {
    pub fn finish(self) -> Result<ParsedStatement, CamtError> {
        let statement_ref = self.statement_ref.ok_or_else(|| invalid("Stmt/Id"))?;
        let iban = self.iban.as_deref().and_then(normalize_iban);
        let account_iban = iban.ok_or_else(|| invalid("Stmt/Acct/Id/IBAN"))?;
        let opening_balance = self.opening.or(self.previous);
        if let (Some(opening), Some(closing)) = (opening_balance, self.closing)
            && opening + self.total != closing
        {
            return Err(CamtError::BalanceMismatch(statement_ref));
        }
        Ok(ParsedStatement {
            statement_ref,
            account_iban,
            from_date: self.from_date,
            to_date: self.to_date,
            opening_balance,
            closing_balance: self.closing,
            transactions: self.transactions,
        })
    }
}
