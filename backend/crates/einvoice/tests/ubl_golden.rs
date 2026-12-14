#![cfg(test)]

use documents::Document;
use ubl_documents::{credit_note, exported, invoice, refused, seller_iban};

#[path = "support/ubl_documents.rs"]
pub mod ubl_documents;

const PLACEHOLDER: &str = "{{SELLER_IBAN}}";
const INVOICE_XML: &str = include_str!("fixtures/invoice.xml");
const CREDIT_NOTE_XML: &str = include_str!("fixtures/credit_note.xml");

type Edit = fn(&mut Document);

#[test]
fn e1_the_golden_invoice_matches_exactly() {
    let file = exported(&invoice());
    let expected = INVOICE_XML.replace(PLACEHOLDER, &seller_iban());
    assert_eq!(file.xml, expected);
    assert_eq!(INVOICE_XML.matches(PLACEHOLDER).count(), 1);
    assert_eq!(file.file_name, "F-2026-0042.xml");
    assert!(!file.used_buyer_reference_fallback);
    assert!(!file.peppol_endpoint_missing);
    assert!(
        file.xml
            .contains("<cbc:BuyerReference>PO-778</cbc:BuyerReference>")
    );
}

#[test]
fn e1_an_optional_line_is_inconsistent() {
    let mut document = invoice();
    document.lines[2].optional = true;
    assert_eq!(refused(&document), einvoice::inconsistent("optional line"));
}

#[test]
fn e2_the_golden_credit_note_matches_exactly() {
    let file = exported(&credit_note());
    assert_eq!(file.xml, CREDIT_NOTE_XML);
    assert!(!CREDIT_NOTE_XML.contains("PaymentMeans"));
    assert_eq!(file.file_name, "C-2026-0007.xml");
    assert!(file.used_buyer_reference_fallback);
    assert!(
        file.xml
            .contains("<cbc:BuyerReference>C-2026-0007</cbc:BuyerReference>")
    );
}

#[test]
fn e3_documents_that_cannot_be_exported_are_refused() {
    let code = |document: &Document| refused(document).code();
    let mut draft = invoice();
    draft.status = documents::DocumentStatus::Draft;
    assert_eq!(code(&draft), "not_exportable_status");
    let mut imported = invoice();
    imported.status = documents::DocumentStatus::Imported;
    assert_eq!(code(&imported), "not_exportable_status");
    let mut quote = invoice();
    quote.kind = documents::DocumentKind::Quote;
    quote.status = documents::DocumentStatus::Sent;
    assert_eq!(code(&quote), "not_exportable_kind");
    quote.status = documents::DocumentStatus::Draft;
    assert_eq!(code(&quote), "not_exportable_kind");
    let mut draft_note = credit_note();
    draft_note.status = documents::DocumentStatus::Draft;
    assert_eq!(code(&draft_note), "not_exportable_status");
    let mut no_iban = invoice();
    no_iban.seller.as_mut().unwrap().iban = None;
    assert_eq!(refused(&no_iban).status_code(), 409);
    assert_eq!(code(&no_iban), "seller_iban_missing");
    let mut no_identifier = invoice();
    let seller = no_identifier.seller.as_mut().unwrap();
    seller.coc_number = None;
    seller.vat_number = None;
    assert_eq!(code(&no_identifier), "seller_identifier_missing");
    let mut note = credit_note();
    note.seller.as_mut().unwrap().iban = None;
    assert_eq!(exported(&note).xml, CREDIT_NOTE_XML);
}

#[test]
fn broken_documents_are_inconsistent() {
    let cases: [(&str, Edit); 10] = [
        ("number", |d| d.number = None),
        ("issue_date", |d| d.issue_date = None),
        ("seller", |d| d.seller = None),
        ("buyer", |d| d.buyer = None),
        ("BR-CO-15", |d| d.totals.payable = "1446.06".into()),
        ("BR-CO-13", |d| d.totals.tax_exclusive = "1249.26".into()),
        ("BR-CO-14", |d| d.totals.vat_total = "196.81".into()),
        ("line kind", |d| d.lines[0].kind = "text".into()),
        ("discount", |d| d.discount_basis_points = None),
        ("amount", |d| d.lines[0].net = "760.000".into()),
    ];
    for (detail, edit) in cases {
        let mut document = invoice();
        edit(&mut document);
        assert_eq!(
            refused(&document),
            einvoice::inconsistent(detail),
            "{detail}"
        );
    }
    let mut tampered = invoice();
    tampered.totals.breakdown[0].taxable = "285.01".into();
    assert_eq!(refused(&tampered), einvoice::inconsistent("BR-S-08"));
    let mut negative = invoice();
    negative.lines[2].effective_unit_price = "-25".into();
    assert_eq!(refused(&negative), einvoice::inconsistent("BR-27"));
    for edit in [
        |d: &mut Document| d.related = None,
        |d: &mut Document| d.related.as_mut().unwrap().number = None,
    ] {
        let mut note = credit_note();
        edit(&mut note);
        assert_eq!(refused(&note), einvoice::inconsistent("related"));
    }
}
