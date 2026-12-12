use inbox::ubl_read::INVOICE;
use inbox::{ReadDocument, ReadError, ReadFailure, ReadLine, Supplier, read_document};

pub const INVOICE_XML: &str = include_str!("../fixtures/supplier-invoice.xml");
pub const CREDIT_XML: &str = include_str!("../fixtures/supplier-credit-note.xml");

pub fn s(text: &str) -> String {
    text.to_string()
}

pub fn endpoint(scheme: &str, value: &str) -> (String, String) {
    (s(scheme), s(value))
}

pub fn line(description: &str, quantity: &str, cents: i64) -> ReadLine {
    ReadLine {
        description: s(description),
        quantity: s(quantity),
        line_extension_cents: cents,
    }
}

pub fn invoice() -> ReadDocument {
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

pub fn edited(from: &str, to: &str) -> String {
    assert!(INVOICE_XML.contains(from), "{from}");
    INVOICE_XML.replacen(from, to, 1)
}

pub fn failure(xml: &str) -> ReadFailure {
    read_document(xml).unwrap_err()
}

pub fn rejected(xml: &str) -> ReadError {
    failure(xml).error
}
