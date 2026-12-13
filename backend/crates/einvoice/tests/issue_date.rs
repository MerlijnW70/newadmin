#![cfg(test)]

use einvoice::codes::payment_terms;
use einvoice::inconsistent;
use ubl_documents::{credit_note, exported, invoice, refused};

#[path = "support/ubl_documents.rs"]
pub mod ubl_documents;

#[test]
fn e2_an_impossible_issue_date_is_refused() {
    let mut document = invoice();
    document.issue_date = Some("2026-02-31".into());
    assert_eq!(refused(&document), inconsistent("issue_date"));
    document.due_date = None;
    assert_eq!(refused(&document), inconsistent("issue_date"));
    let mut note = credit_note();
    note.issue_date = Some("2026-02-31".into());
    assert_eq!(refused(&note), inconsistent("issue_date"));
}

#[test]
fn e2_payment_terms_count_the_days_between_valid_dates() {
    let mut document = invoice();
    document.issue_date = Some("2026-02-28".into());
    document.due_date = Some("2026-03-30".into());
    let xml = exported(&document).xml;
    assert!(
        xml.contains("<cbc:IssueDate>2026-02-28</cbc:IssueDate>"),
        "{xml}"
    );
    let terms = payment_terms(document.locale, 30);
    assert!(xml.contains(&terms), "{terms}");
    document.due_date = Some("2026-02-31".into());
    assert_eq!(refused(&document), inconsistent("date"));
}
