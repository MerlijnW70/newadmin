#![cfg(test)]

use commands::batch::PERMISSION_DENIED;
use invoicing::IssueInvoice;
use issue_world::{World, code, complete, issue, line, s};
use kernel::{AppError, AppResult, MembershipRole as R};
use org::ProfileInput;
use sqlx::types::Uuid;

#[path = "support/issue_world.rs"]
pub mod issue_world;

type Found = Vec<(String, &'static str)>;

fn fields<T: std::fmt::Debug>(result: AppResult<T>) -> Found {
    let Err(AppError::Validation { fields }) = result else {
        panic!("expected Err(AppError::Validation), got {result:?}")
    };
    fields
        .into_iter()
        .map(|f| (f.field, f.code.as_str()))
        .collect()
}

fn pairs(expected: &[(&str, &'static str)]) -> Found {
    expected.iter().map(|(f, c)| (f.to_string(), *c)).collect()
}

#[tokio::test]
async fn e2_every_blocking_problem_is_reported_at_once_and_consumes_no_number() {
    let w = World::new().await;
    let mut partial = complete();
    partial.iban = None;
    partial.coc_number = None;
    w.profile(partial).await;
    let client = w.client("Archived BV").await;
    let draft = w.invoice(client).await;
    w.archive(client, true).await;
    let expected = pairs(&[
        ("client_id", "client_archived"),
        ("profile.coc_number", "required"),
        ("profile.iban", "required"),
    ]);
    assert_eq!(
        fields(w.run(issue(&draft, Some("2026-03-02"))).await),
        expected
    );
    assert_eq!(w.counter("invoice").await, None);
    let audit = w.audit("documents.issue").await;
    assert_eq!(audit[0].0, "error");
    assert!(audit[0].1.get("output").is_none());
    w.profile(complete()).await;
    w.archive(client, false).await;
    let issued = w.run(issue(&draft, Some("2026-03-02"))).await.unwrap();
    assert_eq!(issued.number.as_deref(), Some("F-2026-0001"));
    let mut empty = ProfileInput::default();
    empty.address.country_code = s("NL");
    w.profile(empty).await;
    let next = w.invoice(client).await;
    let all = pairs(&[
        ("profile.legal_name", "required"),
        ("profile.address.street", "required"),
        ("profile.address.postal_code", "required"),
        ("profile.address.city", "required"),
        ("profile.vat_number", "required"),
        ("profile.coc_number", "required"),
        ("profile.iban", "required"),
    ]);
    assert_eq!(fields(w.run(issue(&next, Some("2026-03-02"))).await), all);
    w.drop().await;
}

#[tokio::test]
async fn e3_refusals_name_the_problem() {
    let w = World::new().await;
    let client = w.client("Buyer Test BV").await;
    let empty = w.draft("invoice", client, &[]).await;
    let result = w.run(issue(&empty, Some("2026-03-02"))).await;
    assert_eq!(fields(result), pairs(&[("lines", "empty_document")]));
    let draft = w.invoice(client).await;
    let invalid = pairs(&[("issue_date", "invalid_date")]);
    for bad in ["2999-01-01", "2026-3-02", "2026-02-30", ""] {
        assert_eq!(
            fields(w.run(issue(&draft, Some(bad))).await),
            invalid,
            "{bad}"
        );
    }
    w.run(issue(&draft, Some("2026-03-10"))).await.unwrap();
    let later = w.invoice(client).await;
    let result = w.run(issue(&later, Some("2026-03-09"))).await;
    assert_eq!(code(result), "date_before_last_issued");
    let same = w.run(issue(&later, Some("2026-03-10"))).await.unwrap();
    assert_eq!(same.number.as_deref(), Some("F-2026-0002"));
    let negative = w
        .draft("invoice", client, &[line("-10.00", Some("discount"))])
        .await;
    let result = w.run(issue(&negative, Some("2026-03-10"))).await;
    assert_eq!(
        fields(result),
        pairs(&[("totals.payable", "negative_total")])
    );
    let zero = [line("10.00", None), line("-10.00", Some("discount"))];
    let zero = w.draft("invoice", client, &zero).await;
    let issued = w.run(issue(&zero, Some("2026-03-10"))).await.unwrap();
    assert_eq!(issued.totals.payable, "0.00");
    let quote = w.draft("quote", client, &[line("1.00", None)]).await;
    let result = w.run(issue(&quote, Some("2026-03-10"))).await;
    assert_eq!(code(result), "invalid_transition");
    let ghost = IssueInvoice {
        id: Uuid::new_v4(),
        ..issue(&quote, None)
    };
    assert_eq!(w.run(ghost).await.unwrap_err(), AppError::NotFound);
    w.drop().await;
}

#[tokio::test]
async fn e6_owners_admins_and_bookkeepers_issue_members_and_readers_do_not() {
    let w = World::new().await;
    let client = w.client("Buyer Test BV").await;
    let draft = w.invoice(client).await;
    let denied = AppError::Denied {
        code: PERMISSION_DENIED,
    };
    for role in [R::Member, R::ReadOnly] {
        let result = w.run_as(role, issue(&draft, Some("2026-03-02"))).await;
        assert_eq!(result.unwrap_err(), denied, "{role:?}");
    }
    let issued = w
        .run_as(R::Bookkeeper, issue(&draft, Some("2026-03-02")))
        .await;
    assert_eq!(issued.unwrap().number.as_deref(), Some("F-2026-0001"));
    let next = w.invoice(client).await;
    let issued = w.run_as(R::Admin, issue(&next, Some("2026-03-02"))).await;
    assert_eq!(issued.unwrap().number.as_deref(), Some("F-2026-0002"));
    w.drop().await;
}
