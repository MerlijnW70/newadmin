#![cfg(test)]

use commands::list_recent;
use kernel::codes::{INVALID_AMOUNT, INVALID_DATE, INVALID_LENGTH};
use payment_world::{World, fields, one, record};
use payments::validate::INVALID_METHOD;
use payments::{METHODS, RecordPayment};

#[path = "support/payment_world.rs"]
pub mod payment_world;

#[tokio::test]
async fn r3_record_payment_stores_and_returns_the_payment() {
    let mut w = World::new().await;
    let invoice = w.invoice().await;
    let mut input = record(invoice, "50.5");
    input.method = "card".into();
    input.reference = Some("  RF18 0000 0000 0000 0001  ".into());
    input.note = Some("   ".into());
    let payment = w.run(input).await.unwrap();
    assert_eq!(payment.document_id, invoice);
    assert_eq!(payment.amount, "50.50");
    assert_eq!(payment.paid_on, "2026-01-15");
    assert_eq!(payment.method, "card");
    assert_eq!(
        payment.reference.as_deref(),
        Some("RF18 0000 0000 0000 0001")
    );
    assert_eq!(payment.note, None);
    assert_eq!(payment.created_by, w.user);
    assert_eq!(payment.created_at.len(), 27);
    assert!(!payment.voided);
    assert_eq!((payment.voided_at, payment.voided_by), (None, None));
    assert_eq!(payment.void_reason, None);
    let mut refund = record(invoice, "-0.01");
    refund.note = Some(" Fictional refund ".into());
    let refund = w.run(refund).await.unwrap();
    assert_eq!(refund.amount, "-0.01");
    assert_eq!(refund.note.as_deref(), Some("Fictional refund"));
    let audit = list_recent(w.db(), w.org, 10).await.unwrap();
    assert_eq!(audit.len(), 2);
    assert_eq!(audit[0].command, "payments.record");
    assert_eq!(audit[0].outcome, "ok");
    w.drop().await;
}

#[tokio::test]
async fn r3_amounts_are_non_zero_two_decimal_strings_within_the_limit() {
    let mut w = World::new().await;
    let invoice = w.invoice().await;
    let valid = [
        ("1", "1.00"),
        ("0.5", "0.50"),
        ("-121.00", "-121.00"),
        ("007.10", "7.10"),
        ("999999999.99", "999999999.99"),
        ("-999999999.99", "-999999999.99"),
    ];
    for (text, stored) in valid {
        let payment = w.run(record(invoice, text)).await.unwrap();
        assert_eq!(payment.amount, stored, "{text}");
    }
    let invalid = "0|0.00|-0|-0.0|1.234|1.|.5|+1|1e3| 1|1,00||-|1000000000|1000000000.00|-1000000000.00|abc|1.2.3|--1|1000000000000|1.+5|1.-5|92233720368547758|99999999999999999999";
    for text in invalid.split('|') {
        let result = w.run(record(invoice, text)).await;
        assert_eq!(fields(result), one("amount", INVALID_AMOUNT), "{text}");
    }
    w.drop().await;
}

#[tokio::test]
async fn r3_paid_on_lies_between_2000_and_today_in_amsterdam() {
    let mut w = World::new().await;
    let invoice = w.invoice().await;
    let today = w.day(0).await;
    for date in ["2000-01-01".to_string(), w.day(-1).await, today.clone()] {
        let mut input = record(invoice, "1.00");
        input.paid_on = date.clone();
        assert_eq!(w.run(input).await.unwrap().paid_on, date);
    }
    let invalid = [
        "1999-12-31".to_string(),
        w.day(1).await,
        "2026-02-30".into(),
        "2026-3-01".into(),
        format!(" {today}"),
        String::new(),
    ];
    for date in invalid {
        let mut input = record(invoice, "1.00");
        input.paid_on = date.clone();
        let result = w.run(input).await;
        assert_eq!(fields(result), one("paid_on", INVALID_DATE), "{date}");
    }
    w.drop().await;
}

#[tokio::test]
async fn r3_methods_come_from_the_list() {
    let mut w = World::new().await;
    let invoice = w.invoice().await;
    assert_eq!(
        METHODS,
        [
            "bank_transfer",
            "cash",
            "card",
            "direct_debit",
            "payment_provider",
            "other"
        ]
    );
    for method in METHODS {
        let mut input = record(invoice, "1.00");
        input.method = method.into();
        assert_eq!(w.run(input).await.unwrap().method, method);
    }
    for method in ["", "Cash", "cheque", " cash"] {
        let mut input = record(invoice, "1.00");
        input.method = method.into();
        let result = w.run(input).await;
        assert_eq!(fields(result), one("method", INVALID_METHOD), "{method}");
    }
    w.drop().await;
}

#[tokio::test]
async fn r3_reference_and_note_are_trimmed_and_limited() {
    let mut w = World::new().await;
    let invoice = w.invoice().await;
    let mut input = record(invoice, "1.00");
    input.reference = Some(format!(" {} ", "é".repeat(140)));
    input.note = Some("n".repeat(500));
    let payment = w.run(input).await.unwrap();
    assert_eq!(payment.reference.unwrap().chars().count(), 140);
    assert_eq!(payment.note.unwrap().len(), 500);
    let mut input = record(invoice, "1.00");
    input.reference = Some(String::new());
    let payment = w.run(input).await.unwrap();
    assert_eq!((payment.reference, payment.note), (None, None));
    let mut input = record(invoice, "1.00");
    input.reference = Some("r".repeat(141));
    assert_eq!(fields(w.run(input).await), one("reference", INVALID_LENGTH));
    let mut input = record(invoice, "1.00");
    input.note = Some("n".repeat(501));
    assert_eq!(fields(w.run(input).await), one("note", INVALID_LENGTH));
    let input = RecordPayment {
        document_id: invoice,
        amount: "0".into(),
        paid_on: "1999-01-01".into(),
        method: "cheque".into(),
        reference: Some("r".repeat(141)),
        note: Some("n".repeat(501)),
    };
    let expected = [
        ("amount", "invalid_amount"),
        ("paid_on", "invalid_date"),
        ("method", "invalid_method"),
        ("reference", "invalid_length"),
        ("note", "invalid_length"),
    ]
    .map(|(field, code)| (field.to_string(), code));
    assert_eq!(fields(w.run(input).await), expected);
    w.drop().await;
}
