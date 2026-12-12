#![cfg(test)]

use inbox::sniff::{JPEG_TYPE, PDF_TYPE, PNG_TYPE, XML_TYPE};
use inbox::{Kind, sniff};

const PDF: &[u8] = include_bytes!("fixtures/tiny.pdf");
const PNG: &[u8] = include_bytes!("fixtures/tiny.png");
const JPEG: &[u8] = include_bytes!("fixtures/tiny.jpg");
const INVOICE_XML: &[u8] = include_bytes!("fixtures/supplier-invoice.xml");

#[test]
fn r2_each_signature_names_its_kind() {
    assert_eq!(sniff(PDF), Some(Kind::Pdf));
    assert_eq!(sniff(PNG), Some(Kind::Png));
    assert_eq!(sniff(JPEG), Some(Kind::Jpeg));
    assert_eq!(sniff(INVOICE_XML), Some(Kind::Xml));
    assert_eq!(sniff(b"%PDF-"), Some(Kind::Pdf));
    assert_eq!(sniff(b"\x89PNG\r\n\x1a\n"), Some(Kind::Png));
    assert_eq!(sniff(b"\xFF\xD8\xFF"), Some(Kind::Jpeg));
    assert_eq!(sniff(b"<?xml version=\"1.0\"?><a/>"), Some(Kind::Xml));
    assert_eq!(sniff(b"<Invoice/>"), Some(Kind::Xml));
    assert_eq!(sniff(b"<i"), Some(Kind::Xml));
}

#[test]
fn r2_signatures_must_be_complete_and_first() {
    assert_eq!(sniff(b"%PDF"), None);
    assert_eq!(sniff(b"\x89PNG\r\n\x1a"), None);
    assert_eq!(sniff(b"\xFF\xD8"), None);
    assert_eq!(sniff(b" %PDF-1.4"), None);
    assert_eq!(sniff(b"<?xm"), None);
    assert_eq!(sniff(b"<?php echo 1; ?>"), None);
    assert_eq!(sniff(b"<1>"), None);
    assert_eq!(sniff(b"<!DOCTYPE html>"), None);
    assert_eq!(sniff(b"<"), None);
    assert_eq!(sniff(b"x<a/>"), None);
}

#[test]
fn r2_a_bom_and_whitespace_may_precede_xml() {
    assert_eq!(
        sniff(b"\xEF\xBB\xBF<?xml version=\"1.0\"?>"),
        Some(Kind::Xml)
    );
    assert_eq!(sniff(b"\xEF\xBB\xBF \r\n\t<Invoice/>"), Some(Kind::Xml));
    assert_eq!(sniff(b"\n\n  <Invoice/>"), Some(Kind::Xml));
    assert_eq!(sniff(b"\xEF\xBB\xBF"), None);
    assert_eq!(sniff(b"\xEF\xBB<a/>"), None);
    assert_eq!(sniff(b"\xEF\xBB\xBF\xEF\xBB\xBF<a/>"), None);
    assert_eq!(sniff(b"   "), None);
}

#[test]
fn r2_text_and_empty_files_have_no_kind() {
    assert_eq!(sniff(b""), None);
    assert_eq!(sniff(b"Fictional notes, not an invoice.\n"), None);
    assert_eq!(sniff(b"{\"invoice\": 1}"), None);
}

#[test]
fn r2_e2_only_the_first_bytes_decide() {
    let mut polyglot = PDF.to_vec();
    polyglot.extend_from_slice(b"<html><script>alert(1)</script></html>");
    assert_eq!(sniff(&polyglot), Some(Kind::Pdf));
    let mut html_first = b"<html>".to_vec();
    html_first.extend_from_slice(PDF);
    assert_eq!(sniff(&html_first), Some(Kind::Xml));
    let mut png_then_pdf = PNG.to_vec();
    png_then_pdf.extend_from_slice(PDF);
    assert_eq!(sniff(&png_then_pdf), Some(Kind::Png));
}

#[test]
fn r2_each_kind_has_its_content_type() {
    let types = [Kind::Xml, Kind::Pdf, Kind::Png, Kind::Jpeg].map(Kind::content_type);
    assert_eq!(types, [XML_TYPE, PDF_TYPE, PNG_TYPE, JPEG_TYPE]);
    assert_eq!(
        types,
        [
            "application/xml",
            "application/pdf",
            "image/png",
            "image/jpeg"
        ]
    );
}
