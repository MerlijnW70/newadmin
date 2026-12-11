#![cfg(test)]

use commands::{Command, execute, list_recent};
use db::{Db, TestDb};
use kernel::money::{Currency, Money};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId, UserId};
use payments::status::days_from_civil;
use payments::{METHODS, Payment, RecordPayment, VoidPayment, document_payments, summarize};
use sqlx::types::Uuid;

struct World {
    test_db: TestDb,
    org: TenantId,
    other: TenantId,
    user: UserId,
    numbers: u32,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let mut orgs = Vec::new();
        for slug in ["alpha", "beta"] {
            let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
            let org: Uuid = sqlx::query_scalar(sql)
                .bind(slug)
                .fetch_one(pool)
                .await
                .unwrap();
            let sql = "INSERT INTO clients (organization_id, kind, name) \
                       VALUES ($1, 'company', 'Fictional Buyer BV')";
            sqlx::query(sql).bind(org).execute(pool).await.unwrap();
            orgs.push(TenantId::from_uuid(org));
        }
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@x.test', 'U') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        World {
            test_db,
            org: orgs[0],
            other: orgs[1],
            user: UserId::from_uuid(user),
            numbers: 0,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn document_in(&mut self, org: TenantId, kind: &str, status: &str) -> Uuid {
        self.numbers += 1;
        let number = format!("F-{:04}", self.numbers);
        let imported = status == "imported";
        let mut tx = self.db().pool().begin().await.unwrap();
        let sql = "INSERT INTO documents (organization_id, kind, status, client_id, locale, \
                   number, issue_date, seller, buyer) \
                   SELECT $1, $2, CASE WHEN $4 THEN 'imported' ELSE 'draft' END, id, 'nl', \
                   CASE WHEN $4 THEN $3 END, CASE WHEN $4 THEN DATE '2026-03-01' END, \
                   CASE WHEN $4 THEN '{}'::jsonb END, CASE WHEN $4 THEN '{}'::jsonb END \
                   FROM clients WHERE organization_id = $1 RETURNING id";
        let id: Uuid = sqlx::query_scalar(sql)
            .bind(org.as_uuid())
            .bind(kind)
            .bind(&number)
            .bind(imported)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        let sql = "INSERT INTO document_lines (organization_id, document_id, position, \
                   description, quantity, unit, unit_price, vat_category, vat_basis_points) \
                   VALUES ($1, $2, 1, 'Fictional design', 1, 'piece', 100, 'S', 2100)";
        let query = sqlx::query(sql).bind(org.as_uuid()).bind(id);
        query.execute(&mut *tx).await.unwrap();
        if status != "draft" && !imported {
            let sql = "UPDATE documents SET status = $2, number = $3, \
                       issue_date = DATE '2026-03-01', seller = '{}'::jsonb, \
                       buyer = '{}'::jsonb WHERE id = $1";
            let query = sqlx::query(sql).bind(id).bind(status).bind(&number);
            query.execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
        id
    }

    async fn invoice(&mut self) -> Uuid {
        self.document_in(self.org, "invoice", "issued").await
    }

    async fn run_as<C: Command>(&self, org: TenantId, role: R, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, org, role, cmd).await
    }

    async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        self.run_as(self.org, R::Owner, cmd).await
    }

    async fn day(&self, offset: i32) -> String {
        let sql = "SELECT to_char((now() AT TIME ZONE 'Europe/Amsterdam')::date + $1, \
                   'YYYY-MM-DD')";
        let query = sqlx::query_scalar(sql).bind(offset);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn record(document_id: Uuid, amount: &str) -> RecordPayment {
    RecordPayment {
        document_id,
        amount: amount.into(),
        paid_on: "2026-01-15".into(),
        method: "bank_transfer".into(),
        reference: None,
        note: None,
    }
}

fn void(id: Uuid, reason: &str) -> VoidPayment {
    VoidPayment {
        id,
        reason: reason.into(),
    }
}

fn fields<T: std::fmt::Debug>(result: AppResult<T>) -> Vec<(String, &'static str)> {
    let Err(AppError::Validation { fields }) = result else {
        unreachable!("{result:?}")
    };
    fields.into_iter().map(|f| (f.field, f.code)).collect()
}

fn one(field: &str, code: &'static str) -> Vec<(String, &'static str)> {
    vec![(field.to_string(), code)]
}

fn conflict<T: std::fmt::Debug>(result: AppResult<T>) -> &'static str {
    match result {
        Err(AppError::Conflict { code, .. }) => code,
        other => unreachable!("{other:?}"),
    }
}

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
        assert_eq!(fields(result), one("amount", "invalid_amount"), "{text}");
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
        assert_eq!(fields(result), one("paid_on", "invalid_date"), "{date}");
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
        assert_eq!(fields(result), one("method", "invalid_method"), "{method}");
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
    assert_eq!(
        fields(w.run(input).await),
        one("reference", "invalid_length")
    );
    let mut input = record(invoice, "1.00");
    input.note = Some("n".repeat(501));
    assert_eq!(fields(w.run(input).await), one("note", "invalid_length"));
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
    assert_eq!(fields(result), one("amount", "invalid_amount"));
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
        assert_eq!(fields(result), one("reason", "invalid_length"), "{reason}");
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
