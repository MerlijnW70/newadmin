#![cfg(test)]

use std::time::{Duration, Instant};

use commands::execute;
use db::{Db, TestDb};
use inbox::ubl_read::{FIELD_MISSING, INVOICE_NAMESPACE};
use inbox::upload::read_blocking;
use inbox::{ReadError, ReadFailure, UploadInboxDocument, read_document};
use kernel::codes::XML_TOO_DEEP;
use kernel::xml_path::{MAX_XML_DEPTH, MAX_XML_ELEMENTS};
use kernel::{Actor, ActorKind, MembershipRole, TenantId, UserId};
use uuid::Uuid;

const INVOICE_XML: &str = include_str!("fixtures/supplier-invoice.xml");
const LINE_END: &str = "</cac:InvoiceLine>";

fn open() -> String {
    format!("<Invoice xmlns=\"{INVOICE_NAMESPACE}\">")
}

fn nested(levels: usize) -> String {
    format!(
        "{}{}{}</Invoice>",
        open(),
        "<Nest>".repeat(levels),
        "</Nest>".repeat(levels)
    )
}

fn wide(siblings: usize) -> String {
    format!("{}{}</Invoice>", open(), "<Gap/>".repeat(siblings))
}

fn too_deep() -> ReadFailure {
    ReadFailure {
        error: ReadError {
            code: XML_TOO_DEEP,
            detail: None,
        },
        customer_endpoint: None,
    }
}

fn missing_lines() -> ReadError {
    ReadError {
        code: FIELD_MISSING,
        detail: Some("Invoice/InvoiceLine".into()),
    }
}

fn real_sized(copies: usize) -> String {
    let start = INVOICE_XML.find("<cac:InvoiceLine>").unwrap();
    let end = INVOICE_XML.find(LINE_END).unwrap() + LINE_END.len();
    let line = INVOICE_XML.get(start..end).unwrap();
    let last = INVOICE_XML.rfind(LINE_END).unwrap() + LINE_END.len();
    let mut xml = INVOICE_XML.get(..last).unwrap().to_string();
    xml.push_str(&line.repeat(copies));
    xml.push_str(INVOICE_XML.get(last..).unwrap());
    xml
}

#[test]
fn e2_a_hundred_thousand_nested_elements_are_refused_quickly() {
    let xml = nested(100_000);
    let started = Instant::now();
    let read = read_document(&xml);
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(read, Err(too_deep()));
}

#[test]
fn e2_the_depth_limit_counts_the_root() {
    let fits = read_document(&nested(MAX_XML_DEPTH - 1)).unwrap_err();
    assert_eq!(fits.error, missing_lines());
    assert_eq!(read_document(&nested(MAX_XML_DEPTH)), Err(too_deep()));
    let endpoint = "<cac:AccountingCustomerParty><cac:Party>\
                    <cbc:EndpointID schemeID=\"0106\">12345678</cbc:EndpointID>\
                    </cac:Party></cac:AccountingCustomerParty>";
    let xml = INVOICE_XML.replacen(
        "<cbc:ID>",
        &format!(
            "{endpoint}{}{}<cbc:ID>",
            "<Nest>".repeat(70),
            "</Nest>".repeat(70)
        ),
        1,
    );
    let failure = read_document(&xml).unwrap_err();
    assert_eq!(failure.error.code, XML_TOO_DEEP);
    assert_eq!(
        failure.customer_endpoint,
        Some(("0106".into(), "12345678".into()))
    );
}

#[test]
fn e3_a_million_and_one_siblings_are_refused() {
    assert_eq!(read_document(&wide(MAX_XML_ELEMENTS)), Err(too_deep()));
    let fits = read_document(&wide(MAX_XML_ELEMENTS - 1)).unwrap_err();
    assert_eq!(fits.error, missing_lines());
}

#[test]
fn e3_a_real_sized_file_still_parses() {
    let plain = read_document(INVOICE_XML).unwrap();
    let large = read_document(&real_sized(2_000)).unwrap();
    assert_eq!(large.lines.len(), plain.lines.len() + 2_000);
    assert_eq!(large.lines[plain.lines.len()], plain.lines[0]);
    assert_eq!(large.supplier, plain.supplier);
    assert_eq!(large.payable_cents, plain.payable_cents);
}

#[tokio::test]
async fn r3_reading_off_the_runtime_matches_reading_in_place() {
    for xml in [INVOICE_XML.to_string(), nested(MAX_XML_DEPTH)] {
        let off = read_blocking(xml.clone()).await.unwrap();
        assert_eq!(off, read_document(&xml));
        let name = Some("hostile.xml".to_string());
        let built = UploadInboxDocument::read(name.clone(), xml.clone().into_bytes()).await;
        assert_eq!(
            built.unwrap(),
            UploadInboxDocument::new(name, xml.into_bytes())
        );
    }
    let valid = UploadInboxDocument::new(None, INVOICE_XML.as_bytes().to_vec());
    let deep = UploadInboxDocument::new(None, nested(MAX_XML_DEPTH).into_bytes());
    assert_ne!(valid, deep);
}

async fn organization(db: &Db) -> (TenantId, UserId) {
    let sql = "INSERT INTO organizations (name, slug, coc_number) \
               VALUES ('alpha', 'alpha', '12345678') RETURNING id";
    let tenant: Uuid = sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap();
    let sql = "INSERT INTO users (email, display_name) VALUES ($1, $1) RETURNING id";
    let user: Uuid = sqlx::query_scalar(sql)
        .bind("ann@example.com")
        .fetch_one(db.pool())
        .await
        .unwrap();
    (TenantId::from_uuid(tenant), UserId::from_uuid(user))
}

#[tokio::test]
async fn r2_a_too_deep_upload_is_stored_as_unreadable() {
    let test_db = TestDb::create().await.unwrap();
    let (tenant, user) = organization(test_db.db()).await;
    let actor = Actor {
        user_id: user,
        kind: ActorKind::Human,
    };
    let name = Some("deep.xml".to_string());
    let command = UploadInboxDocument::read(name, nested(100_000).into_bytes()).await;
    let stored = execute(
        test_db.db(),
        actor,
        tenant,
        MembershipRole::Member,
        command.unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(stored.status, "invalid");
    assert_eq!(stored.error_code.as_deref(), Some("xml_too_deep"));
    let name = Some("invoice.xml".to_string());
    let command = UploadInboxDocument::read(name, INVOICE_XML.as_bytes().to_vec()).await;
    let read = execute(
        test_db.db(),
        actor,
        tenant,
        MembershipRole::Member,
        command.unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(read.status, "received");
    test_db.drop_db().await.unwrap();
}
