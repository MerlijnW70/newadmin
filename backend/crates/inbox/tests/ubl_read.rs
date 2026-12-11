#![cfg(test)]

use inbox::ubl_read::{
    AMOUNT_INVALID, CREDIT_NOTE, CREDIT_NOTE_NAMESPACE, FIELD_INVALID, FIELD_MISSING, INVOICE,
    INVOICE_NAMESPACE, MAX_BYTES, TOO_LARGE, UNSUPPORTED_DOCUMENT, XML_DOCTYPE, XML_INVALID, cents,
    has_doctype, is_date, is_decimal,
};
use inbox::{ReadDocument, ReadError, ReadFailure, ReadLine, Supplier, read_document};

const INVOICE_XML: &str = include_str!("fixtures/supplier-invoice.xml");
const CREDIT_XML: &str = include_str!("fixtures/supplier-credit-note.xml");
const DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>";

fn s(text: &str) -> String {
    text.to_string()
}

fn endpoint(scheme: &str, value: &str) -> (String, String) {
    (s(scheme), s(value))
}

fn line(description: &str, quantity: &str, cents: i64) -> ReadLine {
    ReadLine {
        description: s(description),
        quantity: s(quantity),
        line_extension_cents: cents,
    }
}

fn invoice() -> ReadDocument {
    ReadDocument {
        kind: INVOICE,
        number: s("SUP-2026-0101"),
        issue_date: s("2026-03-02"),
        due_date: Some(s("2026-04-01")),
        currency: s("EUR"),
        supplier: Supplier {
            name: s("Fictional Supplier BV"),
            vat: Some(s("BE0123456749")),
            coc: Some(s("0123456749")),
            endpoint: endpoint("9925", "BE0123456749"),
        },
        customer_endpoint: endpoint("0106", "12345678"),
        buyer_reference: Some(s("PO-2026-17")),
        payee_iban: Some(s("BE68539007547034")),
        lines: vec![
            line("Fictional consulting", "2", 20000),
            line("Fictional licence & support", "1.5", 5050),
        ],
        line_extension_cents: 25050,
        tax_exclusive_cents: 25050,
        tax_cents: 5261,
        tax_inclusive_cents: 30311,
        payable_cents: 30311,
    }
}

fn edited(from: &str, to: &str) -> String {
    assert!(INVOICE_XML.contains(from), "{from}");
    INVOICE_XML.replacen(from, to, 1)
}

fn failure(xml: &str) -> ReadFailure {
    read_document(xml).unwrap_err()
}

fn rejected(xml: &str) -> ReadError {
    failure(xml).error
}

fn plain(code: &'static str) -> ReadError {
    ReadError { code, detail: None }
}

fn at(code: &'static str, path: &str) -> ReadError {
    ReadError {
        code,
        detail: Some(s(path)),
    }
}

#[test]
fn r3_codes_and_limits_are_fixed() {
    let codes = [
        XML_DOCTYPE,
        TOO_LARGE,
        XML_INVALID,
        UNSUPPORTED_DOCUMENT,
        FIELD_MISSING,
        FIELD_INVALID,
        AMOUNT_INVALID,
    ];
    let expected = [
        "inbox_xml_doctype",
        "inbox_too_large",
        "inbox_xml_invalid",
        "inbox_unsupported_document",
        "inbox_field_missing",
        "inbox_field_invalid",
        "inbox_amount_invalid",
    ];
    assert_eq!(codes, expected);
    assert_eq!(MAX_BYTES, 10_485_760);
    assert_eq!([INVOICE, CREDIT_NOTE], ["invoice", "credit_note"]);
    assert!(INVOICE_XML.contains(INVOICE_NAMESPACE));
    assert!(CREDIT_XML.contains(CREDIT_NOTE_NAMESPACE));
}

#[test]
fn r3_the_invoice_fixture_is_read_completely() {
    assert_eq!(read_document(INVOICE_XML), Ok(invoice()));
    let bom = format!("\u{feff}{INVOICE_XML}");
    assert_eq!(read_document(&bom), Ok(invoice()));
}

#[test]
fn r3_e4_the_credit_note_keeps_positive_amounts() {
    let mut expected = invoice();
    expected.kind = CREDIT_NOTE;
    expected.number = s("SUP-2026-0102");
    expected.issue_date = s("2026-03-09");
    expected.due_date = None;
    expected.buyer_reference = None;
    expected.customer_endpoint = endpoint("9944", "NL123456789B01");
    expected.payee_iban = Some(s("DE89370400440532013000"));
    assert_eq!(read_document(CREDIT_XML), Ok(expected));
}

#[test]
fn r3_e1_any_doctype_is_rejected_before_parsing() {
    let doctype = INVOICE_XML.replacen(DECLARATION, "<!DOCTYPE Invoice>", 1);
    assert_eq!(
        failure(&doctype),
        ReadFailure {
            error: plain(XML_DOCTYPE),
            customer_endpoint: None,
        }
    );
    let lower = INVOICE_XML.replacen(DECLARATION, "<!doctype Invoice>", 1);
    assert_eq!(rejected(&lower), plain(XML_DOCTYPE));
    let late = format!("{INVOICE_XML}<!DocType x>");
    assert_eq!(rejected(&late), plain(XML_DOCTYPE));
    assert!(has_doctype("<!DOCTYPE"));
    assert!(!has_doctype("<!DOCTYP"));
    assert!(!has_doctype("<!-- DOCTYPE -->"));
}

#[test]
fn r3_e1_the_billion_laughs_payload_is_rejected() {
    let mut payload = s("<?xml version=\"1.0\"?>\n<!DOCTYPE lolz [\n<!ENTITY lol \"lol\">\n");
    for level in 1..10 {
        let previous = if level == 1 {
            s("lol")
        } else {
            format!("lol{}", level - 1)
        };
        let refs = format!("&{previous};").repeat(10);
        payload.push_str(&format!("<!ENTITY lol{level} \"{refs}\">\n"));
    }
    payload.push_str("]>\n<Invoice xmlns=\"urn:oasis:names:specification:ubl:schema:xsd:Invoice-2\">&lol9;</Invoice>");
    assert_eq!(rejected(&payload), plain(XML_DOCTYPE));
    let undeclared = edited("SUP-2026-0101", "&lol9;");
    assert_eq!(rejected(&undeclared), plain(XML_INVALID));
}

#[test]
fn r3_input_over_ten_mebibytes_is_rejected() {
    let padding = " ".repeat(MAX_BYTES - INVOICE_XML.len());
    let exact = format!("{INVOICE_XML}{padding}");
    assert_eq!(exact.len(), MAX_BYTES);
    assert_eq!(read_document(&exact), Ok(invoice()));
    let over = format!("{exact} ");
    assert_eq!(
        failure(&over),
        ReadFailure {
            error: plain(TOO_LARGE),
            customer_endpoint: None,
        }
    );
    let doctype_and_large = format!("<!DOCTYPE x>{exact}");
    assert_eq!(rejected(&doctype_and_large), plain(TOO_LARGE));
}

#[test]
fn r3_malformed_xml_is_rejected() {
    let cases = [
        s(""),
        s("not xml"),
        INVOICE_XML.replacen("</Invoice>", "", 1),
        edited("</cbc:ID>", "</cbc:Name>"),
        edited("SUP-2026-0101", "SUP\u{0}0101"),
        format!("{INVOICE_XML}<Invoice xmlns=\"{INVOICE_NAMESPACE}\"/>"),
    ];
    for xml in &cases {
        assert_eq!(rejected(xml), plain(XML_INVALID), "{xml:.80}");
    }
    let unclosed = INVOICE_XML.replacen("</Invoice>", "", 1);
    let known = Some(endpoint("0106", "12345678"));
    assert_eq!(failure(&unclosed).customer_endpoint, known);
    let early = edited("<cbc:ID>SUP-2026-0101</cbc:ID>", "<cbc:ID>x</cbc:Name>");
    assert_eq!(failure(&early).customer_endpoint, None);
}

#[test]
fn r3_another_root_element_is_unsupported() {
    let order = "<Order xmlns=\"urn:oasis:names:specification:ubl:schema:xsd:Order-2\"/>";
    assert_eq!(rejected(order), plain(UNSUPPORTED_DOCUMENT));
    let foreign = INVOICE_XML.replacen(INVOICE_NAMESPACE, "urn:example:invoice", 1);
    assert_eq!(rejected(&foreign), plain(UNSUPPORTED_DOCUMENT));
    let swapped = INVOICE_XML.replacen(INVOICE_NAMESPACE, CREDIT_NOTE_NAMESPACE, 1);
    assert_eq!(rejected(&swapped), plain(UNSUPPORTED_DOCUMENT));
}

#[test]
fn r3_a_missing_field_gives_its_path() {
    let cases = [
        ("<cbc:ID>SUP-2026-0101</cbc:ID>", "Invoice/ID"),
        (
            "<cbc:IssueDate>2026-03-02</cbc:IssueDate>",
            "Invoice/IssueDate",
        ),
        (
            "<cbc:DocumentCurrencyCode>EUR</cbc:DocumentCurrencyCode>",
            "Invoice/DocumentCurrencyCode",
        ),
        (
            "<cbc:RegistrationName>Fictional Supplier BV</cbc:RegistrationName>",
            "Invoice/AccountingSupplierParty/Party/PartyLegalEntity/RegistrationName",
        ),
        (
            "<cbc:EndpointID schemeID=\"9925\">BE0123456749</cbc:EndpointID>",
            "Invoice/AccountingSupplierParty/Party/EndpointID",
        ),
        (
            "<cbc:TaxAmount currencyID=\"EUR\">52.61</cbc:TaxAmount>",
            "Invoice/TaxTotal/TaxAmount",
        ),
        (
            "<cbc:LineExtensionAmount currencyID=\"EUR\">250.50</cbc:LineExtensionAmount>",
            "Invoice/LegalMonetaryTotal/LineExtensionAmount",
        ),
        (
            "<cbc:TaxExclusiveAmount currencyID=\"EUR\">250.50</cbc:TaxExclusiveAmount>",
            "Invoice/LegalMonetaryTotal/TaxExclusiveAmount",
        ),
        (
            "<cbc:TaxInclusiveAmount currencyID=\"EUR\">303.11</cbc:TaxInclusiveAmount>",
            "Invoice/LegalMonetaryTotal/TaxInclusiveAmount",
        ),
        (
            "<cbc:PayableAmount currencyID=\"EUR\">303.11</cbc:PayableAmount>",
            "Invoice/LegalMonetaryTotal/PayableAmount",
        ),
        (
            "<cbc:Name>Fictional consulting</cbc:Name>",
            "Invoice/InvoiceLine/Item/Name",
        ),
        (
            "<cbc:InvoicedQuantity unitCode=\"HUR\">2</cbc:InvoicedQuantity>",
            "Invoice/InvoiceLine/InvoicedQuantity",
        ),
        (
            "<cbc:LineExtensionAmount currencyID=\"EUR\">200.00</cbc:LineExtensionAmount>",
            "Invoice/InvoiceLine/LineExtensionAmount",
        ),
    ];
    for (element, path) in cases {
        let found = failure(&edited(element, ""));
        assert_eq!(found.error, at(FIELD_MISSING, path));
        assert_eq!(found.customer_endpoint, Some(endpoint("0106", "12345678")));
    }
    let customer = "<cbc:EndpointID schemeID=\"0106\">12345678</cbc:EndpointID>";
    let found = failure(&edited(customer, ""));
    let path = "Invoice/AccountingCustomerParty/Party/EndpointID";
    assert_eq!(
        found,
        ReadFailure {
            error: at(FIELD_MISSING, path),
            customer_endpoint: None,
        }
    );
    let empty = edited(
        customer,
        "<cbc:EndpointID schemeID=\"0106\"> </cbc:EndpointID>",
    );
    assert_eq!(rejected(&empty), at(FIELD_MISSING, path));
    let unschemed = edited(customer, "<cbc:EndpointID>12345678</cbc:EndpointID>");
    let scheme_path = format!("{path}/@schemeID");
    assert_eq!(rejected(&unschemed), at(FIELD_MISSING, &scheme_path));
    let blank = edited(
        customer,
        "<cbc:EndpointID schemeID=\" \">12345678</cbc:EndpointID>",
    );
    assert_eq!(rejected(&blank), at(FIELD_MISSING, &scheme_path));
    let self_closed = edited("<cbc:ID>SUP-2026-0101</cbc:ID>", "<cbc:ID/>");
    assert_eq!(rejected(&self_closed), at(FIELD_MISSING, "Invoice/ID"));
}

#[test]
fn r3_a_document_without_lines_is_missing_its_line() {
    let start = INVOICE_XML.find("  <cac:InvoiceLine>").unwrap();
    let end = INVOICE_XML.find("</Invoice>").unwrap();
    let bare = format!("{}{}", &INVOICE_XML[..start], &INVOICE_XML[end..]);
    assert_eq!(rejected(&bare), at(FIELD_MISSING, "Invoice/InvoiceLine"));
    let credit_start = CREDIT_XML.find("  <cac:CreditNoteLine>").unwrap();
    let credit_end = CREDIT_XML.find("</CreditNote>").unwrap();
    let credit = format!(
        "{}{}",
        &CREDIT_XML[..credit_start],
        &CREDIT_XML[credit_end..]
    );
    let path = "CreditNote/CreditNoteLine";
    assert_eq!(rejected(&credit), at(FIELD_MISSING, path));
    let quantity = "<cbc:CreditedQuantity unitCode=\"HUR\">2</cbc:CreditedQuantity>";
    let unquantified = CREDIT_XML.replacen(quantity, "", 1);
    let quantity_path = "CreditNote/CreditNoteLine/CreditedQuantity";
    assert_eq!(rejected(&unquantified), at(FIELD_MISSING, quantity_path));
}

#[test]
fn r3_malformed_dates_and_quantities_are_invalid() {
    let cases = [
        (
            "<cbc:IssueDate>2026-03-02<",
            "<cbc:IssueDate>2026-02-30<",
            "Invoice/IssueDate",
        ),
        (
            "<cbc:DueDate>2026-04-01<",
            "<cbc:DueDate>01-04-2026<",
            "Invoice/DueDate",
        ),
        (
            "unitCode=\"HUR\">2<",
            "unitCode=\"HUR\">two<",
            "Invoice/InvoiceLine/InvoicedQuantity",
        ),
    ];
    for (from, to, path) in cases {
        assert_eq!(rejected(&edited(from, to)), at(FIELD_INVALID, path));
    }
    let undated = edited("<cbc:DueDate>2026-04-01</cbc:DueDate>", "");
    assert_eq!(read_document(&undated).unwrap().due_date, None);
}

#[test]
fn r3_amounts_with_more_than_two_decimals_are_rejected() {
    let cases = [
        (
            ">303.11</cbc:PayableAmount>",
            ">303.110</cbc:PayableAmount>",
            "Invoice/LegalMonetaryTotal/PayableAmount",
        ),
        (
            ">52.61</cbc:TaxAmount>",
            ">52.615</cbc:TaxAmount>",
            "Invoice/TaxTotal/TaxAmount",
        ),
        (
            ">200.00</cbc:LineExtensionAmount>",
            ">200.001</cbc:LineExtensionAmount>",
            "Invoice/InvoiceLine/LineExtensionAmount",
        ),
        (
            ">250.50</cbc:TaxExclusiveAmount>",
            ">abc</cbc:TaxExclusiveAmount>",
            "Invoice/LegalMonetaryTotal/TaxExclusiveAmount",
        ),
    ];
    for (from, to, path) in cases {
        let found = failure(&edited(from, to));
        assert_eq!(found.error, at(AMOUNT_INVALID, path));
        assert_eq!(found.customer_endpoint, Some(endpoint("0106", "12345678")));
    }
}

#[test]
fn r3_the_vat_number_comes_from_the_vat_tax_scheme_only() {
    let other = edited("<cbc:ID>VAT</cbc:ID>", "<cbc:ID>GST</cbc:ID>");
    assert_eq!(read_document(&other).unwrap().supplier.vat, None);
    let unschemed = edited(
        "<cac:TaxScheme>\n          <cbc:ID>VAT</cbc:ID>\n        </cac:TaxScheme>",
        "",
    );
    assert_eq!(read_document(&unschemed).unwrap().supplier.vat, None);
    let second = "</cac:PartyTaxScheme>\n      <cac:PartyTaxScheme><cbc:CompanyID>BE0999999999</cbc:CompanyID><cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme></cac:PartyTaxScheme>";
    let doubled = edited("</cac:PartyTaxScheme>", second);
    let vat = read_document(&doubled).unwrap().supplier.vat;
    assert_eq!(vat, Some(s("BE0123456749")));
    let no_coc = edited(
        "<cbc:CompanyID schemeID=\"0208\">0123456749</cbc:CompanyID>",
        "",
    );
    assert_eq!(read_document(&no_coc).unwrap().supplier.coc, None);
}

#[test]
fn r3_only_the_tax_total_in_the_document_currency_counts() {
    let foreign = "<cac:TaxTotal>\n    <cbc:TaxAmount currencyID=\"USD\">57.00</cbc:TaxAmount>\n  </cac:TaxTotal>\n  <cac:TaxTotal>";
    let both = edited("<cac:TaxTotal>", foreign);
    assert_eq!(read_document(&both).unwrap().tax_cents, 5261);
    let second = "</cac:TaxTotal>\n  <cac:TaxTotal>\n    <cbc:TaxAmount currencyID=\"EUR\">1.00</cbc:TaxAmount>\n  </cac:TaxTotal>";
    let twice = edited("</cac:TaxTotal>", second);
    assert_eq!(read_document(&twice).unwrap().tax_cents, 5261);
    let only_foreign = edited("currencyID=\"EUR\">52.61<", "currencyID=\"USD\">52.61<");
    assert_eq!(
        rejected(&only_foreign),
        at(FIELD_MISSING, "Invoice/TaxTotal/TaxAmount")
    );
}

#[test]
fn r3_first_values_win_and_text_is_unescaped() {
    let account = "<cac:PayeeFinancialAccount>\n      <cbc:ID>BE68539007547034</cbc:ID>\n    </cac:PayeeFinancialAccount>";
    let twice = edited(
        account,
        &format!(
            "{account}<cac:PayeeFinancialAccount><cbc:ID>DE89370400440532013000</cbc:ID></cac:PayeeFinancialAccount>"
        ),
    );
    assert_eq!(
        read_document(&twice).unwrap().payee_iban,
        Some(s("BE68539007547034"))
    );
    let without = edited(account, "");
    assert_eq!(read_document(&without).unwrap().payee_iban, None);
    let referenced = edited("SUP-2026-0101</cbc:ID>", "SUP&#45;2026&#x2D;0101</cbc:ID>");
    assert_eq!(read_document(&referenced).unwrap().number, "SUP-2026-0101");
    let cdata = edited(
        "<cbc:BuyerReference>PO-2026-17<",
        "<cbc:BuyerReference><![CDATA[PO<17>]]><",
    );
    let reference = read_document(&cdata).unwrap().buyer_reference;
    assert_eq!(reference, Some(s("PO<17>")));
    let spaced = edited(
        "<cbc:BuyerReference>PO-2026-17<",
        "<cbc:BuyerReference>  PO-9  <",
    );
    assert_eq!(
        read_document(&spaced).unwrap().buyer_reference,
        Some(s("PO-9"))
    );
}

#[test]
fn r3_amount_quantity_and_date_helpers() {
    let amounts = [
        ("0", Some(0)),
        ("12", Some(1200)),
        ("12.5", Some(1250)),
        ("12.05", Some(1205)),
        ("-3.10", Some(-310)),
        ("12.", Some(1200)),
        ("12.345", None),
        (".5", None),
        ("", None),
        ("-", None),
        ("1,50", None),
        ("+1", None),
        ("99999999999999999999", None),
        ("92233720368547758.08", None),
    ];
    for (text, expected) in amounts {
        assert_eq!(cents(text), expected, "{text}");
    }
    for valid in ["1", "1.5", "-2", "0.125", "10.000"] {
        assert!(is_decimal(valid), "{valid}");
    }
    for invalid in ["", "-", "1.", ".5", "1e3", "1,5", "two"] {
        assert!(!is_decimal(invalid), "{invalid}");
    }
    for valid in [
        "2026-03-02",
        "2024-02-29",
        "2000-02-29",
        "2026-12-31",
        "2026-04-30",
    ] {
        assert!(is_date(valid), "{valid}");
    }
    let invalid = [
        "2026-02-29",
        "1900-02-29",
        "2026-04-31",
        "2026-13-01",
        "2026-00-10",
        "2026-01-00",
        "0000-01-01",
        "2026-1-01",
        "26-01-01",
        "2026/01/01",
        "2026-01-01-01",
        "",
    ];
    for text in invalid {
        assert!(!is_date(text), "{text}");
    }
}
