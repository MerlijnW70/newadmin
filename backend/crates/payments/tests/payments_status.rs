#![cfg(test)]

use commands::list_recent;
use kernel::codes::{INVALID_AMOUNT, INVALID_LENGTH};
use kernel::money::{Currency, Money};
use kernel::{AppError, AppResult, MembershipRole as R};
use payment_world::{World, fields, one, record};
use payments::status::days_from_civil;
use payments::{Payment, VoidPayment, document_payments, summarize};
use sqlx::types::Uuid;

#[path = "support/payment_world.rs"]
pub mod payment_world;

fn void(id: Uuid, reason: &str) -> VoidPayment {
    VoidPayment {
        id,
        reason: reason.into(),
    }
}

fn conflict<T: std::fmt::Debug>(result: AppResult<T>) -> &'static str {
    match result {
        Err(AppError::Conflict { code, .. }) => code.as_str(),
        other => unreachable!("{other:?}"),
    }
}

#[tokio::test]
async fn r3_only_issued_or_imported_invoices_take_payments() {
    let mut w = World::new().await;
    let imported = w.document_in(w.org, "invoice", "imported").await;
    let payment = w.run(record(imported, "121.00")).await.unwrap();
    assert_eq!(payment.document_id, imported);
    let org = w.org;
    let refused = [
        w.document_in(org, "invoice", "draft").await,
        w.document_in(org, "quote", "draft").await,
        w.document_in(org, "quote", "sent").await,
        w.document_in(org, "credit_note", "imported").await,
    ];
    for id in refused {
        let result = w.run(record(id, "1.00")).await;
        assert_eq!(conflict(result), "not_payable_document", "{id}");
    }
    let foreign = w.document_in(w.other, "invoice", "issued").await;
    for id in [foreign, Uuid::from_u128(9)] {
        let result = w.run(record(id, "1.00")).await;
        assert!(matches!(result, Err(AppError::NotFound)), "{result:?}");
    }
    let result = w.run(record(refused[0], "0")).await;
    assert_eq!(fields(result), one("amount", INVALID_AMOUNT));
    w.drop().await;
}

#[tokio::test]
async fn r3_void_marks_the_payment_once() {
    let mut w = World::new().await;
    let invoice = w.invoice().await;
    let payment = w.run(record(invoice, "10.00")).await.unwrap();
    let voided = w.run(void(payment.id, "  Booked twice  ")).await.unwrap();
    assert!(voided.voided);
    assert_eq!(voided.void_reason.as_deref(), Some("Booked twice"));
    assert_eq!(voided.voided_by, Some(w.user));
    assert_eq!(voided.voided_at.as_deref().map(str::len), Some(27));
    assert_eq!((voided.id, voided.amount.as_str()), (payment.id, "10.00"));
    let again = w.run(void(payment.id, "Again")).await;
    assert_eq!(conflict(again), "payment_voided");
    let unknown = w.run(void(Uuid::from_u128(5), "Gone")).await;
    assert!(matches!(unknown, Err(AppError::NotFound)), "{unknown:?}");
    let other = w.run(record(invoice, "1.00")).await.unwrap();
    let foreign = w
        .run_as(w.other, R::Owner, void(other.id, "Other tenant"))
        .await;
    assert!(matches!(foreign, Err(AppError::NotFound)), "{foreign:?}");
    for reason in ["", "   ", &"r".repeat(201)] {
        let result = w.run(void(other.id, reason)).await;
        assert_eq!(fields(result), one("reason", INVALID_LENGTH), "{reason}");
    }
    let kept = w.run(void(other.id, &"r".repeat(200))).await.unwrap();
    assert_eq!(kept.void_reason.unwrap().len(), 200);
    let listed = document_payments(w.db(), w.org, invoice).await.unwrap();
    let flags: Vec<bool> = listed.payments.iter().map(|p| p.voided).collect();
    assert_eq!(flags, [true, true]);
    w.drop().await;
}

#[tokio::test]
async fn r3_roles_without_invoices_issue_are_denied_and_audited() {
    let mut w = World::new().await;
    let invoice = w.invoice().await;
    let denied = w.run_as(w.org, R::Member, record(invoice, "1.00")).await;
    assert_eq!(denied.unwrap_err().code(), "permission_denied");
    let payment = w
        .run_as(w.org, R::Bookkeeper, record(invoice, "1.00"))
        .await;
    let payment: Payment = payment.unwrap();
    let denied = w.run_as(w.org, R::ReadOnly, void(payment.id, "No")).await;
    assert_eq!(denied.unwrap_err().code(), "permission_denied");
    let audit = list_recent(w.db(), w.org, 10).await.unwrap();
    let rows: Vec<(&str, &str)> = audit
        .iter()
        .map(|a| (a.command.as_str(), a.outcome.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("payments.void", "denied"),
            ("payments.record", "ok"),
            ("payments.record", "denied"),
        ]
    );
    assert_eq!(audit[2].input["amount"], "1.00");
    w.drop().await;
}

#[tokio::test]
async fn r5_document_payments_list_oldest_first_and_stay_in_their_tenant() {
    let mut w = World::new().await;
    let invoice = w.invoice().await;
    let mut late = record(invoice, "30.00");
    late.paid_on = "2026-02-01".into();
    let late = w.run(late).await.unwrap();
    let early = w.run(record(invoice, "20.00")).await.unwrap();
    let dropped = w.run(record(invoice, "70.00")).await.unwrap();
    w.run(void(dropped.id, "Wrong invoice")).await.unwrap();
    let listed = document_payments(w.db(), w.org, invoice).await.unwrap();
    let ids: Vec<Uuid> = listed.payments.iter().map(|p| p.id).collect();
    assert_eq!(ids, [early.id, dropped.id, late.id]);
    assert!(listed.payments[1].voided);
    let summary = &listed.summary;
    assert_eq!(
        (summary.due.as_str(), summary.paid.as_str()),
        ("121.00", "50.00")
    );
    assert_eq!(
        (summary.outstanding.as_str(), summary.status.as_str()),
        ("71.00", "partial")
    );
    assert!(!summary.overdue);
    let hidden = document_payments(w.db(), w.other, invoice).await;
    assert!(matches!(hidden, Err(AppError::NotFound)), "{hidden:?}");
    let org = w.org;
    for id in [
        w.document_in(org, "quote", "sent").await,
        w.document_in(org, "invoice", "draft").await,
        Uuid::from_u128(3),
    ] {
        let result = document_payments(w.db(), w.org, id).await;
        assert!(matches!(result, Err(AppError::NotFound)), "{result:?}");
    }
    w.drop().await;
}

fn eur(cents: i64) -> Money {
    Money::from_cents(cents, Currency::Eur)
}

#[test]
fn r4_statuses_follow_the_outstanding_amount_then_the_paid_amount() {
    let today = (2026, 3, 10);
    let cases = [
        (12_100, 0, "121.00", "open"),
        (12_100, 5_000, "71.00", "partial"),
        (12_100, 12_100, "0.00", "settled"),
        (0, 0, "0.00", "settled"),
        (12_100, 12_101, "-0.01", "overpaid"),
        (-12_100, 0, "-121.00", "overpaid"),
        (12_100, -100, "122.00", "partial"),
    ];
    for (due, paid, outstanding, status) in cases {
        let summary = summarize(eur(due), eur(paid), None, today);
        assert_eq!(summary.due, eur(due).to_plain_string());
        assert_eq!(summary.paid, eur(paid).to_plain_string());
        assert_eq!(summary.outstanding, outstanding, "{due} {paid}");
        assert_eq!(summary.status, status, "{due} {paid}");
        assert!(!summary.overdue);
        assert_eq!(summary.days_overdue, 0);
    }
}

#[test]
fn r4_overdue_needs_an_outstanding_amount_and_a_past_due_date() {
    let today = (2026, 3, 10);
    let cases = [
        (12_100, 0, Some((2026, 2, 28)), true, 10),
        (12_100, 100, Some((2026, 3, 9)), true, 1),
        (12_100, 0, Some((2025, 3, 10)), true, 365),
        (12_100, 0, Some((2024, 3, 10)), true, 730),
        (12_100, 0, Some((2026, 3, 10)), false, 0),
        (12_100, 0, Some((2026, 4, 1)), false, 0),
        (12_100, 0, None, false, 0),
        (12_100, 12_100, Some((2026, 1, 1)), false, 0),
        (12_100, 12_200, Some((2026, 1, 1)), false, 0),
    ];
    for (due, paid, due_date, overdue, days) in cases {
        let summary = summarize(eur(due), eur(paid), due_date, today);
        assert_eq!(summary.overdue, overdue, "{due_date:?}");
        assert_eq!(summary.days_overdue, days, "{due_date:?}");
    }
    let summary = summarize(eur(i64::MIN), eur(1), None, today);
    assert_eq!(summary.status, "overpaid");
}

#[test]
fn r4_day_numbers_count_from_the_unix_epoch() {
    assert_eq!(days_from_civil((1970, 1, 1)), 0);
    assert_eq!(days_from_civil((2000, 1, 1)), 10_957);
    assert_eq!(days_from_civil((2000, 3, 1)), 11_017);
    assert_eq!(days_from_civil((2026, 12, 31)), 20_818);
    assert_eq!(days_from_civil((1969, 12, 31)), -1);
    assert_eq!(
        days_from_civil((2024, 2, 29)) + 1,
        days_from_civil((2024, 3, 1))
    );
    assert_eq!(
        days_from_civil((2100, 3, 1)) - days_from_civil((2100, 2, 28)),
        1
    );
}
