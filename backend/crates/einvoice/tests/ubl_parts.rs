#![cfg(test)]

use kernel::Locale;
use ubl_documents::{credit_note, exported, invoice, refused};

#[path = "support/ubl_documents.rs"]
pub mod ubl_documents;

#[test]
fn e4_the_buyer_reference_falls_back_to_the_number() {
    let mut document = invoice();
    document.buyer_reference = None;
    let file = exported(&document);
    assert!(file.used_buyer_reference_fallback);
    let fallback = "<cbc:BuyerReference>F-2026-0042</cbc:BuyerReference>";
    assert!(file.xml.contains(fallback));
    document.buyer_reference = Some(String::new());
    assert!(exported(&document).used_buyer_reference_fallback);
}

fn party(xml: &str, wrapper: &str) -> String {
    let start = xml.find(&format!("<{wrapper}>")).unwrap();
    let end = xml.find(&format!("</{wrapper}>")).unwrap();
    xml.get(start..end).unwrap().to_string()
}

#[test]
fn e5_a_consumer_has_no_endpoint_and_no_tax_scheme() {
    let mut document = invoice();
    let buyer = document.buyer.as_mut().unwrap();
    buyer.kind = "person".into();
    buyer.name = "Jan Test".into();
    buyer.coc_number = None;
    buyer.vat_number = None;
    buyer.email = None;
    let file = exported(&document);
    assert!(file.peppol_endpoint_missing);
    let customer = party(&file.xml, "cac:AccountingCustomerParty");
    assert!(!customer.contains("EndpointID"));
    assert!(!customer.contains("PartyTaxScheme"));
    assert!(!customer.contains("cac:Contact"));
    let legal = "<cac:PartyLegalEntity>\n        <cbc:RegistrationName>Jan Test</cbc:RegistrationName>\n      </cac:PartyLegalEntity>";
    assert!(customer.contains(legal), "{customer}");
    let buyer = document.buyer.as_mut().unwrap();
    buyer.vat_number = Some("NL987654321B01".into());
    let file = exported(&document);
    assert!(!file.peppol_endpoint_missing);
    let customer = party(&file.xml, "cac:AccountingCustomerParty");
    assert!(customer.contains("<cbc:EndpointID schemeID=\"9944\">NL987654321B01</cbc:EndpointID>"));
    assert!(!customer.contains("PartyTaxScheme"));
}

#[test]
fn e6_reverse_charge_has_a_zero_percent_exempt_subtotal() {
    let xml = exported(&invoice()).xml;
    let subtotal = "<cac:TaxSubtotal>
      <cbc:TaxableAmount currencyID=\"EUR\">285.00</cbc:TaxableAmount>
      <cbc:TaxAmount currencyID=\"EUR\">0.00</cbc:TaxAmount>
      <cac:TaxCategory>
        <cbc:ID>AE</cbc:ID>
        <cbc:Percent>0</cbc:Percent>
        <cbc:TaxExemptionReasonCode>VATEX-EU-AE</cbc:TaxExemptionReasonCode>";
    assert!(xml.contains(subtotal));
}

#[test]
fn descriptions_and_notes_are_escaped() {
    let mut document = invoice();
    document.lines[2].description = "Fish & <chips> \"x\"".into();
    document.notes = Some("A & B".into());
    let xml = exported(&document).xml;
    assert!(xml.contains("<cbc:Name>Fish &amp; &lt;chips&gt; &quot;x&quot;</cbc:Name>"));
    assert!(xml.contains("<cbc:Note>A &amp; B</cbc:Note>"));
}

#[test]
fn optional_parts_are_left_out_when_missing() {
    let mut document = invoice();
    document.due_date = None;
    document.notes = None;
    let seller = document.seller.as_mut().unwrap();
    seller.bic = None;
    seller.coc_number = None;
    seller.phone = None;
    seller.email = None;
    seller.address.street = None;
    let xml = exported(&document).xml;
    for gone in [
        "DueDate",
        "PaymentTerms",
        "FinancialInstitutionBranch",
        "cbc:Note",
    ] {
        assert!(!xml.contains(gone), "{gone}");
    }
    let supplier = party(&xml, "cac:AccountingSupplierParty");
    assert!(supplier.contains("<cbc:EndpointID schemeID=\"9944\">NL123456789B01</cbc:EndpointID>"));
    assert!(!supplier.contains("schemeID=\"0106\""));
    assert!(!supplier.contains("cac:Contact"));
    assert!(!supplier.contains("StreetName"));
    let seller = document.seller.as_mut().unwrap();
    seller.vat_number = None;
    seller.coc_number = Some("12345678".into());
    seller.email = Some("billing@seller.test".into());
    let xml = exported(&document).xml;
    let supplier = party(&xml, "cac:AccountingSupplierParty");
    assert!(!supplier.contains("PartyTaxScheme"));
    let contact =
        "<cac:Contact>\n        <cbc:ElectronicMail>billing@seller.test</cbc:ElectronicMail>";
    assert!(supplier.contains(contact), "{supplier}");
}

#[test]
fn payment_terms_follow_the_locale_and_the_days() {
    let mut document = invoice();
    document.locale = Locale::En;
    document.due_date = Some("2026-03-03".into());
    let xml = exported(&document).xml;
    assert!(xml.contains("<cbc:Note>Payment within 1 day</cbc:Note>"));
    assert!(xml.contains("<cbc:AllowanceChargeReason>Discount 5%</cbc:AllowanceChargeReason>"));
    document.due_date = Some("2026-13-03".into());
    assert_eq!(refused(&document), einvoice::inconsistent("date"));
    document.due_date = Some("2026-03-03".into());
    document.issue_date = Some("x".into());
    assert_eq!(refused(&document), einvoice::inconsistent("issue_date"));
}

#[test]
fn a_credit_note_with_a_due_date_gets_payment_means() {
    let mut note = credit_note();
    note.due_date = Some("2026-03-23".into());
    let xml = exported(&note).xml;
    let means = "</cac:AccountingCustomerParty>
  <cac:PaymentMeans>
    <cbc:PaymentMeansCode>58</cbc:PaymentMeansCode>
    <cbc:PaymentDueDate>2026-03-23</cbc:PaymentDueDate>
  </cac:PaymentMeans>
  <cac:AllowanceCharge>";
    assert!(xml.contains(means), "{xml}");
    assert!(!xml.contains("<cbc:DueDate>"));
    assert!(!xml.contains("PaymentTerms"));
    let mut bare = credit_note();
    bare.related.as_mut().unwrap().issue_date = None;
    let xml = exported(&bare).xml;
    let reference = "<cac:InvoiceDocumentReference>\n      <cbc:ID>F-2026-0042</cbc:ID>\n    </cac:InvoiceDocumentReference>";
    assert!(xml.contains(reference), "{xml}");
}
