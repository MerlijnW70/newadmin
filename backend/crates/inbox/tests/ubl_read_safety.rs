#![cfg(test)]

use inbox::ubl_read::{
    AMOUNT_INVALID, CREDIT_NOTE, CREDIT_NOTE_NAMESPACE, FIELD_INVALID, FIELD_MISSING, INVOICE,
    INVOICE_NAMESPACE, MAX_BYTES, TOO_LARGE, UNSUPPORTED_DOCUMENT, XML_DOCTYPE, XML_INVALID,
    has_doctype,
};
use inbox::{ReadError, ReadFailure, read_document};
use kernel::Code;
use ubl_input::{CREDIT_XML, INVOICE_XML, edited, endpoint, failure, invoice, rejected, s};

#[path = "support/ubl_input.rs"]
pub mod ubl_input;

const DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>";

fn plain(code: Code) -> ReadError {
    ReadError { code, detail: None }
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
