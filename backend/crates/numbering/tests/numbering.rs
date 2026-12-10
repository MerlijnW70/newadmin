#![cfg(test)]

use std::collections::BTreeSet;

use commands::{Command, execute};
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, Permission};
use kernel::{TenantId, UserId};
use numbering::series::{invalid_next, stale_version, would_reuse_number};
use numbering::{
    Kind, Numbering, Reset, SeriesView, SetNext, UpdateSeries, allocate, get_numbering,
};

struct World {
    test_db: TestDb,
    org: TenantId,
    other: TenantId,
    user: UserId,
}

fn field_codes<T: std::fmt::Debug>(result: AppResult<T>) -> Vec<(String, &'static str)> {
    match result.unwrap_err() {
        AppError::Validation { fields } => fields.into_iter().map(|f| (f.field, f.code)).collect(),
        _ => Vec::new(),
    }
}

fn one(field: &str, code: &'static str) -> Vec<(String, &'static str)> {
    vec![(field.to_string(), code)]
}

fn update(kind: Kind, version: i32, template: &str, reset: &str) -> UpdateSeries {
    UpdateSeries {
        kind,
        expected_version: version,
        template: template.into(),
        reset: reset.into(),
    }
}

fn set_next(kind: Kind, period_date: Option<&str>, next: u32) -> SetNext {
    SetNext {
        kind,
        period_date: period_date.map(String::from),
        next,
    }
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let mut orgs = Vec::new();
        for slug in ["alpha", "beta"] {
            let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
            let id = sqlx::query_scalar(sql).bind(slug).fetch_one(pool).await;
            orgs.push(TenantId::from_uuid(id.unwrap()));
        }
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@x.test', 'U') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        World {
            org: orgs[0],
            other: orgs[1],
            user: UserId::from_uuid(user),
            test_db,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn run<C: Command>(&self, org: TenantId, role: R, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, org, role, cmd).await
    }

    async fn allocate(&self, org: TenantId, kind: &str, date: &str) -> AppResult<String> {
        let mut tx = self.db().tenant_tx(org).await?;
        let number = allocate(tx.conn(), org, kind, date).await?;
        tx.commit().await?;
        Ok(number)
    }

    async fn numbers(&self, org: TenantId, kind: &str, date: &str, count: usize) -> Vec<String> {
        let mut numbers = Vec::new();
        for _ in 0..count {
            numbers.push(self.allocate(org, kind, date).await.unwrap());
        }
        numbers
    }

    async fn today(&self) -> (String, String, String) {
        let sql = "SELECT to_char(d, 'YYYY'), to_char(d, 'YYYY-MM'), to_char(d, 'YYYYMM') \
                   FROM (SELECT (now() AT TIME ZONE 'Europe/Amsterdam')::date AS d) t";
        sqlx::query_as(sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn view(
    kind: Kind,
    template: &str,
    reset: Reset,
    version: i32,
    period: &str,
    next: String,
) -> SeriesView {
    SeriesView {
        kind,
        template: template.into(),
        reset,
        version,
        next_number: next,
        period: period.into(),
    }
}

#[test]
fn command_metadata_and_kinds_are_fixed() {
    assert_eq!(UpdateSeries::NAME, "numbering.update_series");
    assert_eq!(SetNext::NAME, "numbering.set_next");
    assert_eq!(UpdateSeries::PERMISSION, Permission::OrgManage);
    assert_eq!(SetNext::PERMISSION, Permission::OrgManage);
    assert_eq!(Kind::ALL, [Kind::Invoice, Kind::Quote, Kind::CreditNote]);
    for (kind, text) in [
        (Kind::Invoice, "invoice"),
        (Kind::Quote, "quote"),
        (Kind::CreditNote, "credit_note"),
    ] {
        assert_eq!(kind.as_str(), text);
        assert_eq!(Kind::parse(text), Ok(kind));
    }
    for bad in ["foo", "Invoice", ""] {
        let error = Kind::parse(bad).unwrap_err();
        assert_eq!(error.code(), "invalid_kind");
        assert_eq!(error.status_code(), 400);
    }
    assert_eq!(stale_version().code(), "stale_version");
    assert_eq!(would_reuse_number().code(), "would_reuse_number");
    assert_eq!(would_reuse_number().status_code(), 409);
    assert_eq!(
        field_codes::<()>(Err(invalid_next())),
        one("next", "invalid_next")
    );
}

#[tokio::test]
async fn e1_a_new_organization_gets_the_default_series() {
    let w = World::new().await;
    let (year, _, _) = w.today().await;
    let numbering = get_numbering(w.db(), w.org).await.unwrap();
    let invoice = SeriesView {
        kind: Kind::Invoice,
        template: "F-{YYYY}-{SEQ:4}".into(),
        reset: Reset::Yearly,
        version: 0,
        next_number: format!("F-{year}-0001"),
        period: year.clone(),
    };
    let quote = SeriesView {
        kind: Kind::Quote,
        template: "O-{YYYY}-{SEQ:4}".into(),
        next_number: format!("O-{year}-0001"),
        ..invoice.clone()
    };
    let credit_note = SeriesView {
        kind: Kind::CreditNote,
        template: "C-{YYYY}-{SEQ:4}".into(),
        next_number: format!("C-{year}-0001"),
        ..invoice.clone()
    };
    assert_eq!(
        numbering,
        Numbering {
            series: vec![invoice, quote, credit_note]
        }
    );
    w.numbers(w.org, "invoice", &format!("{year}-01-01"), 3)
        .await;
    let numbering = get_numbering(w.db(), w.org).await.unwrap();
    assert_eq!(numbering.series[0].next_number, format!("F-{year}-0004"));
    assert_eq!(numbering.series[1].next_number, format!("O-{year}-0001"));
    w.drop().await;
}

#[tokio::test]
async fn e4_allocation_counts_per_period_and_rolls_back_without_a_gap() {
    let w = World::new().await;
    let numbers = w.numbers(w.org, "invoice", "2026-12-31", 3).await;
    assert_eq!(numbers, ["F-2026-0001", "F-2026-0002", "F-2026-0003"]);
    assert_eq!(
        w.allocate(w.org, "invoice", "2027-01-01").await.unwrap(),
        "F-2027-0001"
    );
    assert_eq!(
        w.allocate(w.org, "quote", "2026-12-31").await.unwrap(),
        "O-2026-0001"
    );
    let mut tx = w.db().tenant_tx(w.org).await.unwrap();
    let lost = allocate(tx.conn(), w.org, "invoice", "2027-01-02").await;
    assert_eq!(lost.unwrap(), "F-2027-0002");
    tx.rollback().await.unwrap();
    assert_eq!(
        w.allocate(w.org, "invoice", "2027-01-02").await.unwrap(),
        "F-2027-0002"
    );
    let bad_kind = w.allocate(w.org, "foo", "2027-01-02").await.unwrap_err();
    assert_eq!(bad_kind.code(), "invalid_kind");
    let bad_date = w.allocate(w.org, "invoice", "2027-02-29").await;
    assert_eq!(field_codes(bad_date), one("date", "invalid_date"));
    w.drop().await;
}

#[tokio::test]
async fn e4_monthly_and_never_series_use_their_periods() {
    let w = World::new().await;
    let monthly = update(Kind::Invoice, 0, "INV-{YYYY}{MM}-{SEQ:4}", "monthly");
    w.run(w.org, R::Owner, monthly).await.unwrap();
    assert_eq!(
        w.numbers(w.org, "invoice", "2026-11-30", 2).await[1],
        "INV-202611-0002"
    );
    assert_eq!(
        w.allocate(w.org, "invoice", "2026-12-01").await.unwrap(),
        "INV-202612-0001"
    );
    let never = update(Kind::Quote, 0, "Q{SEQ:2}", "never");
    w.run(w.org, R::Admin, never).await.unwrap();
    w.numbers(w.org, "quote", "2026-12-31", 99).await;
    assert_eq!(
        w.allocate(w.org, "quote", "2027-01-01").await.unwrap(),
        "Q100"
    );
    w.drop().await;
}

#[tokio::test]
async fn e5_twenty_concurrent_allocations_are_consecutive() {
    let w = World::new().await;
    let mut tasks = Vec::new();
    for _ in 0..20 {
        let db = w.db().clone();
        let org = w.org;
        tasks.push(tokio::spawn(async move {
            let mut tx = db.tenant_tx(org).await.unwrap();
            let number = allocate(tx.conn(), org, "invoice", "2026-06-15")
                .await
                .unwrap();
            tx.commit().await.unwrap();
            number
        }));
    }
    let mut found = BTreeSet::new();
    for task in tasks {
        assert!(found.insert(task.await.unwrap()));
    }
    let expected: BTreeSet<String> = (1..=20).map(|n| format!("F-2026-{n:04}")).collect();
    assert_eq!(found, expected);
    w.drop().await;
}

#[tokio::test]
async fn e6_set_next_moves_the_counter_forward_only() {
    let w = World::new().await;
    let day = Some("2026-05-01");
    w.numbers(w.org, "invoice", "2026-05-01", 2).await;
    let lower = w
        .run(w.org, R::Owner, set_next(Kind::Invoice, day, 2))
        .await;
    assert_eq!(lower, Err(would_reuse_number()));
    let zero = w
        .run(w.org, R::Owner, set_next(Kind::Invoice, day, 0))
        .await;
    assert_eq!(zero, Err(would_reuse_number()));
    let same = w
        .run(w.org, R::Owner, set_next(Kind::Invoice, day, 3))
        .await;
    assert_eq!(same.unwrap().version, 0);
    assert_eq!(
        w.allocate(w.org, "invoice", "2026-02-01").await.unwrap(),
        "F-2026-0003"
    );
    w.run(w.org, R::Owner, set_next(Kind::Invoice, day, 845))
        .await
        .unwrap();
    assert_eq!(
        w.allocate(w.org, "invoice", "2026-08-01").await.unwrap(),
        "F-2026-0845"
    );
    let future = set_next(Kind::Invoice, Some("2027-03-01"), 10);
    w.run(w.org, R::Admin, future).await.unwrap();
    assert_eq!(
        w.allocate(w.org, "invoice", "2026-09-01").await.unwrap(),
        "F-2026-0846"
    );
    assert_eq!(
        w.allocate(w.org, "invoice", "2027-12-31").await.unwrap(),
        "F-2027-0010"
    );
    let first = w
        .run(
            w.org,
            R::Owner,
            set_next(Kind::Invoice, Some("2028-01-01"), 1),
        )
        .await;
    assert!(first.is_ok());
    assert_eq!(
        w.allocate(w.org, "invoice", "2028-01-01").await.unwrap(),
        "F-2028-0001"
    );
    let max = set_next(Kind::Invoice, Some("2029-01-01"), 2_147_483_647);
    w.run(w.org, R::Owner, max).await.unwrap();
    let huge = set_next(Kind::Invoice, Some("2030-01-01"), 2_147_483_648);
    let huge = w.run(w.org, R::Owner, huge).await;
    assert_eq!(field_codes(huge), one("next", "invalid_next"));
    let bad = w
        .run(
            w.org,
            R::Owner,
            set_next(Kind::Invoice, Some("2026-02-30"), 5),
        )
        .await;
    assert_eq!(field_codes(bad), one("period_date", "invalid_date"));
    w.drop().await;
}

#[tokio::test]
async fn e6_set_next_without_a_date_targets_today() {
    let w = World::new().await;
    let (year, _, _) = w.today().await;
    let saved = w
        .run(w.org, R::Owner, set_next(Kind::Quote, None, 500))
        .await;
    let next = format!("O-{year}-0500");
    let expected = view(
        Kind::Quote,
        "O-{YYYY}-{SEQ:4}",
        Reset::Yearly,
        0,
        &year,
        next,
    );
    assert_eq!(saved, Ok(expected.clone()));
    let numbering = get_numbering(w.db(), w.org).await.unwrap();
    assert_eq!(numbering.series[1], expected);
    let date = format!("{year}-06-01");
    assert_eq!(
        w.allocate(w.org, "quote", &date).await.unwrap(),
        format!("O-{year}-0500")
    );
    w.drop().await;
}

#[tokio::test]
async fn e7_update_series_is_versioned_and_validated() {
    let w = World::new().await;
    let (year, month, compact) = w.today().await;
    let template = "INV-{YYYY}{MM}-{SEQ:4}";
    let saved = w
        .run(
            w.org,
            R::Owner,
            update(Kind::Invoice, 0, template, "monthly"),
        )
        .await;
    let next = format!("INV-{compact}-0001");
    let expected = view(Kind::Invoice, template, Reset::Monthly, 1, &month, next);
    assert_eq!(saved, Ok(expected.clone()));
    let again = w
        .run(
            w.org,
            R::Owner,
            update(Kind::Invoice, 0, template, "monthly"),
        )
        .await;
    assert_eq!(again, Err(stale_version()));
    let later = w
        .run(
            w.org,
            R::Admin,
            update(Kind::Invoice, 1, "F{YY}-{SEQ:3}", "yearly"),
        )
        .await;
    let short = &year[2..];
    let next = format!("F{short}-001");
    let yearly = view(
        Kind::Invoice,
        "F{YY}-{SEQ:3}",
        Reset::Yearly,
        2,
        &year,
        next,
    );
    assert_eq!(later, Ok(yearly.clone()));
    for version in [1, 3, -1] {
        let stale = update(Kind::Invoice, version, template, "monthly");
        assert_eq!(w.run(w.org, R::Owner, stale).await, Err(stale_version()));
    }
    let bad = w
        .run(
            w.org,
            R::Owner,
            update(Kind::Invoice, 2, "F-{SEQ:4}", "yearly"),
        )
        .await;
    assert_eq!(field_codes(bad), one("reset", "reset_needs_period_token"));
    let bad = w
        .run(
            w.org,
            R::Owner,
            update(Kind::Quote, 0, "F {SEQ:4}", "never"),
        )
        .await;
    assert_eq!(field_codes(bad), one("template", "invalid_template"));
    let numbering = get_numbering(w.db(), w.org).await.unwrap();
    assert_eq!(numbering.series[0], yearly);
    assert_eq!(numbering.series[1].version, 0);
    let untouched = get_numbering(w.db(), w.other).await.unwrap();
    assert_eq!(untouched.series[0].template, "F-{YYYY}-{SEQ:4}");
    w.drop().await;
}

#[tokio::test]
async fn e7_members_are_denied_and_tenants_are_isolated() {
    let w = World::new().await;
    for role in [R::Member, R::Bookkeeper, R::ReadOnly] {
        let denied = w
            .run(
                w.org,
                role,
                update(Kind::Invoice, 0, "F{YYYY}{SEQ:4}", "yearly"),
            )
            .await;
        assert_eq!(denied.unwrap_err().code(), "permission_denied", "{role:?}");
        let denied = w.run(w.org, role, set_next(Kind::Invoice, None, 9)).await;
        assert_eq!(denied.unwrap_err().code(), "permission_denied", "{role:?}");
    }
    w.numbers(w.other, "invoice", "2026-03-03", 5).await;
    let elsewhere = set_next(Kind::Invoice, Some("2026-03-03"), 70);
    w.run(w.other, R::Owner, elsewhere).await.unwrap();
    assert_eq!(
        w.allocate(w.org, "invoice", "2026-03-03").await.unwrap(),
        "F-2026-0001"
    );
    assert_eq!(
        w.allocate(w.other, "invoice", "2026-03-03").await.unwrap(),
        "F-2026-0070"
    );
    w.drop().await;
}

#[tokio::test]
async fn a_corrupt_stored_series_is_an_internal_error() {
    let w = World::new().await;
    let mut tx = w.db().tenant_tx(w.org).await.unwrap();
    sqlx::query("INSERT INTO number_series VALUES ($1, 'invoice', 'x', 'yearly', 1)")
        .bind(w.org.as_uuid())
        .execute(tx.conn())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let error = get_numbering(w.db(), w.org).await.unwrap_err();
    assert_eq!(
        error,
        AppError::Internal("stored numbering series is invalid: x".into())
    );
    w.drop().await;
}

#[tokio::test]
async fn counters_and_series_are_tenant_rows_without_delete() {
    let w = World::new().await;
    w.allocate(w.org, "invoice", "2026-03-03").await.unwrap();
    let mut tx = w.db().tenant_tx(w.other).await.unwrap();
    let seen: i64 = sqlx::query_scalar("SELECT count(*) FROM number_counters")
        .fetch_one(tx.conn())
        .await
        .unwrap();
    assert_eq!(seen, 0);
    tx.commit().await.unwrap();
    for table in ["number_counters", "number_series"] {
        let mut tx = w.db().tenant_tx(w.org).await.unwrap();
        let sql = format!("DELETE FROM {table}");
        let refused = sqlx::query(&sql).execute(tx.conn()).await;
        assert!(refused.is_err(), "{table}");
        tx.rollback().await.unwrap();
    }
    w.drop().await;
}
