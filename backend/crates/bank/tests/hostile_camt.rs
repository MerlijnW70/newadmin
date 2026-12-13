#![cfg(test)]

pub mod support;

use std::time::{Duration, Instant};

use bank::model::XML_TOO_DEEP;
use bank::{CamtError, ImportStatement, parse_camt053};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use kernel::AppError;
use kernel::xml_path::{MAX_XML_DEPTH, MAX_XML_ELEMENTS};
use support::{ACCOUNT, Version, World, credit, document, statement};

const OPEN: &str = "<Document xmlns=\"urn:iso:std:iso:20022:tech:xsd:camt.053.001.02\">";

fn nested(levels: usize) -> String {
    format!(
        "{OPEN}{}{}</Document>",
        "<Nest>".repeat(levels),
        "</Nest>".repeat(levels)
    )
}

fn wide(siblings: usize) -> String {
    format!("{OPEN}{}</Document>", "<Gap/>".repeat(siblings))
}

fn valid() -> String {
    let entries = (1..=500).map(|_| credit("1.00")).collect();
    document(Version::V02, &[statement("STMT-WIDE", entries)])
}

#[test]
fn e2_a_hundred_thousand_nested_elements_are_refused_quickly() {
    let xml = nested(100_000);
    let started = Instant::now();
    let parsed = parse_camt053(xml.as_bytes());
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(parsed, Err(CamtError::XmlTooDeep));
}

#[test]
fn e2_the_depth_limit_counts_the_root() {
    let fits = parse_camt053(nested(MAX_XML_DEPTH - 1).as_bytes());
    assert_eq!(fits, Err(CamtError::Invalid("Stmt".into())));
    let deep = parse_camt053(nested(MAX_XML_DEPTH).as_bytes());
    assert_eq!(deep, Err(CamtError::XmlTooDeep));
}

#[test]
fn e2_too_deep_answers_xml_too_deep_with_status_400() {
    let error = CamtError::XmlTooDeep;
    assert_eq!(error.code(), XML_TOO_DEEP);
    assert_eq!(XML_TOO_DEEP.as_str(), "xml_too_deep");
    let message = "The file is nested deeper than 64 levels or holds more than 1000000 elements";
    assert_eq!(error.message(), message);
    let app = AppError::from(error);
    assert_eq!(
        (app.code().as_str(), app.status_code()),
        ("xml_too_deep", 400)
    );
}

#[test]
fn e3_a_million_and_one_siblings_are_refused() {
    let parsed = parse_camt053(wide(MAX_XML_ELEMENTS).as_bytes());
    assert_eq!(parsed, Err(CamtError::XmlTooDeep));
    let fits = parse_camt053(wide(MAX_XML_ELEMENTS - 1).as_bytes());
    assert_eq!(fits, Err(CamtError::Invalid("Stmt".into())));
}

#[test]
fn e3_a_real_sized_statement_still_parses() {
    let parsed = parse_camt053(valid().as_bytes()).unwrap();
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].statement_ref, "STMT-WIDE");
    assert_eq!(parsed[0].account_iban, ACCOUNT);
    assert_eq!(parsed[0].transactions.len(), 500);
}

#[test]
fn r2_an_unclosed_file_names_its_innermost_element() {
    let cases = [
        (OPEN.to_string(), "Document"),
        (format!("{OPEN}<BkToCstmrStmt>"), "BkToCstmrStmt"),
        (format!("{OPEN}<BkToCstmrStmt><Stmt><Ntry>"), "Ntry"),
    ];
    for (xml, element) in cases {
        let parsed = parse_camt053(xml.as_bytes());
        assert_eq!(parsed, Err(CamtError::Invalid(element.into())), "{xml}");
    }
    let outside =
        format!("{OPEN}<A><B><Ntry><NtryDtls><TxDtls/></NtryDtls></Ntry></B></A></Document>");
    let parsed = parse_camt053(outside.as_bytes());
    assert_eq!(parsed, Err(CamtError::Invalid("Stmt".into())));
}

#[tokio::test]
async fn r3_commands_hold_the_parse_from_when_they_are_built() {
    let xml = valid();
    let read = ImportStatement::read(xml.as_bytes()).await.unwrap();
    assert_eq!(read, ImportStatement::from_bytes(xml.as_bytes()));
    let encoded = STANDARD.encode(xml.as_bytes());
    assert_eq!(ImportStatement::from_base64(&encoded), read);
    assert_eq!(read.xml_base64, encoded);
    let deep = nested(MAX_XML_DEPTH);
    let refused = ImportStatement::read(deep.as_bytes()).await.unwrap();
    assert_eq!(refused, ImportStatement::from_bytes(deep.as_bytes()));
    assert_ne!(refused, read);
    let undecodable = ImportStatement::from_base64("***");
    let restored: ImportStatement =
        serde_json::from_value(serde_json::json!({ "xml_base64": "***" })).unwrap();
    assert_eq!(restored, undecodable);
    assert_ne!(undecodable, ImportStatement::from_base64(""));
}

#[tokio::test]
async fn r3_a_too_deep_import_is_refused_and_stores_nothing() {
    let w = World::new().await;
    let deep = nested(100_000);
    let command = ImportStatement::read(deep.as_bytes()).await.unwrap();
    let error = w.run(command).await.unwrap_err();
    assert_eq!(
        (error.code().as_str(), error.status_code()),
        ("xml_too_deep", 400)
    );
    assert_eq!(w.count("bank_statements").await, 0);
    let imported = w.run(ImportStatement::read(valid().as_bytes()).await.unwrap());
    assert_eq!(imported.await.unwrap().statements.len(), 1);
    assert_eq!(w.count("bank_transactions").await, 500);
    w.drop().await;
}
