pub mod codes;
pub mod lines;
pub mod parties;
pub mod rules;
pub mod totals;
pub mod writer;

use documents::{Document, DocumentKind, DocumentStatus};
use kernel::Code;
use kernel::date::Date;
use kernel::{AppError, AppResult};
use serde::Serialize;

use crate::codes::payment_terms;
use crate::parties::{buyer_endpoint, participant_for};
use crate::totals::{Sign, amounts};
use crate::writer::{Export, write};

pub const UBL_INCONSISTENT: Code = Code::new("ubl_inconsistent");
pub const NOT_EXPORTABLE_STATUS: Code = Code::new("not_exportable_status");
pub const NOT_EXPORTABLE_KIND: Code = Code::new("not_exportable_kind");
pub const SELLER_IBAN_MISSING: Code = Code::new("seller_iban_missing");
pub const SELLER_IDENTIFIER_MISSING: Code = Code::new("seller_identifier_missing");

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UblFile {
    pub xml: String,
    pub file_name: String,
    pub used_buyer_reference_fallback: bool,
    pub peppol_endpoint_missing: bool,
}

pub fn inconsistent(detail: &str) -> AppError {
    AppError::Internal(format!("{UBL_INCONSISTENT}: {detail}"))
}

fn refused(code: Code, message: &str) -> AppError {
    AppError::Conflict {
        code,
        message: message.into(),
    }
}

pub fn file_name(number: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    let name: String = number
        .chars()
        .map(|c| if safe(c) { c } else { '_' })
        .collect();
    format!("{name}.xml")
}

fn exportable(document: &Document) -> AppResult<bool> {
    let credit = match document.kind {
        DocumentKind::Invoice => false,
        DocumentKind::CreditNote => true,
        DocumentKind::Quote => {
            let message = "Only invoices and credit notes can be exported";
            return Err(refused(NOT_EXPORTABLE_KIND, message));
        }
    };
    if document.status != DocumentStatus::Issued {
        let message = "Only issued documents can be exported";
        return Err(refused(NOT_EXPORTABLE_STATUS, message));
    }
    Ok(credit)
}

fn terms(document: &Document, issued: Date) -> AppResult<Option<String>> {
    let Some(due_date) = document.due_date.as_deref() else {
        return Ok(None);
    };
    let due = Date::parse(due_date).ok_or_else(|| inconsistent("date"))?;
    Ok(Some(payment_terms(document.locale, issued.days_until(due))))
}

pub fn to_ubl(document: &Document) -> AppResult<UblFile> {
    let credit = exportable(document)?;
    let missing = |field: &str| inconsistent(field);
    let number = document
        .number
        .as_deref()
        .ok_or_else(|| missing("number"))?;
    let issue_date = document.issue_date.as_deref();
    let issue_date = issue_date.ok_or_else(|| missing("issue_date"))?;
    let issued = Date::parse(issue_date).ok_or_else(|| missing("issue_date"))?;
    let seller = document.seller.as_ref().ok_or_else(|| missing("seller"))?;
    let buyer = document.buyer.as_ref().ok_or_else(|| missing("buyer"))?;
    let seller_endpoint =
        participant_for(seller.coc_number.as_deref(), seller.vat_number.as_deref()).ok_or_else(
            || {
                let message = "The seller needs a KvK or VAT number";
                refused(SELLER_IDENTIFIER_MISSING, message)
            },
        )?;
    if !credit && seller.iban.is_none() {
        let message = "The seller needs an IBAN";
        return Err(refused(SELLER_IBAN_MISSING, message));
    }
    let billing = if credit {
        let related = document
            .related
            .as_ref()
            .ok_or_else(|| missing("related"))?;
        let related_number = related.number.as_deref();
        let related_number = related_number.ok_or_else(|| missing("related"))?;
        Some((related_number, related.issue_date.as_deref()))
    } else {
        None
    };
    let amounts = amounts(document, Sign { negate: credit })?;
    rules::check(&amounts)?;
    let reference = document.buyer_reference.as_deref();
    let reference = reference.filter(|reference| !reference.is_empty());
    let export = Export {
        credit,
        number,
        issue_date,
        due_date: document.due_date.as_deref(),
        notes: document.notes.as_deref(),
        currency: &document.currency,
        buyer_reference: reference.unwrap_or(number),
        billing,
        seller,
        seller_endpoint,
        buyer,
        payment_terms: if credit {
            None
        } else {
            terms(document, issued)?
        },
        amounts: &amounts,
    };
    let xml = write(&export).map_err(|error| AppError::Internal(error.to_string()))?;
    Ok(UblFile {
        xml,
        file_name: file_name(number),
        used_buyer_reference_fallback: reference.is_none(),
        peppol_endpoint_missing: buyer_endpoint(buyer).is_none(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_keep_only_safe_characters() {
        assert_eq!(file_name("F-2026.0001_a"), "F-2026.0001_a.xml");
        assert_eq!(file_name("F/2026/0001"), "F_2026_0001.xml");
        assert_eq!(file_name("A B\"é:"), "A_B___.xml");
    }

    #[test]
    fn error_codes_are_fixed() {
        let codes = [
            UBL_INCONSISTENT,
            NOT_EXPORTABLE_STATUS,
            NOT_EXPORTABLE_KIND,
            SELLER_IBAN_MISSING,
            SELLER_IDENTIFIER_MISSING,
        ];
        let expected = [
            "ubl_inconsistent",
            "not_exportable_status",
            "not_exportable_kind",
            "seller_iban_missing",
            "seller_identifier_missing",
        ];
        assert_eq!(codes, expected);
        assert_eq!(
            inconsistent("x"),
            AppError::Internal("ubl_inconsistent: x".into())
        );
        let error = refused(SELLER_IBAN_MISSING, "m");
        assert_eq!(
            (error.status_code(), error.code().as_str()),
            (409, "seller_iban_missing")
        );
    }
}
