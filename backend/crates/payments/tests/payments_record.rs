#![cfg(test)]

use std::time::Duration;

use commands::{execute, list_recent};
use kernel::codes::{INVALID_AMOUNT, INVALID_DATE, INVALID_LENGTH};
use kernel::{Actor, ActorKind, MembershipRole as R};
use payment_world::{World, fields, one, record};
use payments::validate::INVALID_METHOD;
use payments::{METHODS, RecordPayment, lock_invoices};
use sqlx::types::Uuid;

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

async fn waiting(w: &World) -> i64 {
    let sql = "SELECT count(*) FROM pg_locks l JOIN pg_stat_activity a ON a.pid = l.pid \
               WHERE NOT l.granted AND a.datname = current_database()";
    sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn r3_invoices_are_locked_in_id_order_and_a_payment_waits_for_the_lock() {
    let mut w = World::new().await;
    let first = w.invoice().await;
    let second = w.invoice().await;
    let mut holder = w.db().tenant_tx(w.org).await.unwrap();
    let unknown = Uuid::from_u128(7);
    let locked = lock_invoices(holder.conn(), &[second, unknown, first, second])
        .await
        .unwrap();
    let mut expected = vec![first, second];
    expected.sort();
    assert_eq!(locked, expected);
    let (db, org, user) = (w.db().clone(), w.org, w.user);
    let task = tokio::spawn(async move {
        let actor = Actor {
            user_id: user,
            kind: ActorKind::Human,
        };
        execute(&db, actor, org, R::Owner, record(first, "1.00")).await
    });
    for _ in 0..500 {
        if waiting(&w).await == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(waiting(&w).await, 1);
    let count = "SELECT count(*) FROM payments";
    let none: i64 = sqlx::query_scalar(count)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(none, 0);
    holder.commit().await.unwrap();
    let payment = task.await.unwrap().unwrap();
    assert_eq!(payment.document_id, first);
    w.drop().await;
}
