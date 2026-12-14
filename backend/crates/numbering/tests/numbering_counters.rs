#![cfg(test)]

use std::collections::BTreeSet;

use documents::DocumentKind;
use kernel::MembershipRole as R;
use kernel::codes::INVALID_DATE;
use numbering::series::INVALID_NEXT;
use numbering::series::would_reuse_number;
use numbering::{Reset, allocate, get_numbering};
use numbering_world::{World, field_codes, one, set_next, update, view};

#[path = "support/numbering_world.rs"]
pub mod numbering_world;

#[tokio::test]
async fn e4_allocation_counts_per_period_and_rolls_back_without_a_gap() {
    let w = World::new().await;
    let numbers = w
        .numbers(w.org, documents::DocumentKind::Invoice, "2026-12-31", 3)
        .await;
    assert_eq!(numbers, ["F-2026-0001", "F-2026-0002", "F-2026-0003"]);
    assert_eq!(
        w.allocate(w.org, documents::DocumentKind::Invoice, "2027-01-01")
            .await
            .unwrap(),
        "F-2027-0001"
    );
    assert_eq!(
        w.allocate(w.org, documents::DocumentKind::Quote, "2026-12-31")
            .await
            .unwrap(),
        "O-2026-0001"
    );
    let mut tx = w.db().tenant_tx(w.org).await.unwrap();
    let lost = allocate(
        tx.conn(),
        w.org,
        documents::DocumentKind::Invoice,
        "2027-01-02",
    )
    .await;
    assert_eq!(lost.unwrap(), "F-2027-0002");
    tx.rollback().await.unwrap();
    assert_eq!(
        w.allocate(w.org, documents::DocumentKind::Invoice, "2027-01-02")
            .await
            .unwrap(),
        "F-2027-0002"
    );
    let bad_date = w
        .allocate(w.org, documents::DocumentKind::Invoice, "2027-02-29")
        .await;
    assert_eq!(field_codes(bad_date), one("date", INVALID_DATE));
    w.drop().await;
}

#[tokio::test]
async fn e4_monthly_and_never_series_use_their_periods() {
    let w = World::new().await;
    let monthly = update(
        DocumentKind::Invoice,
        0,
        "INV-{YYYY}{MM}-{SEQ:4}",
        "monthly",
    );
    w.run(w.org, R::Owner, monthly).await.unwrap();
    assert_eq!(
        w.numbers(w.org, documents::DocumentKind::Invoice, "2026-11-30", 2)
            .await[1],
        "INV-202611-0002"
    );
    assert_eq!(
        w.allocate(w.org, documents::DocumentKind::Invoice, "2026-12-01")
            .await
            .unwrap(),
        "INV-202612-0001"
    );
    let never = update(DocumentKind::Quote, 0, "Q{SEQ:2}", "never");
    w.run(w.org, R::Admin, never).await.unwrap();
    w.numbers(w.org, documents::DocumentKind::Quote, "2026-12-31", 99)
        .await;
    assert_eq!(
        w.allocate(w.org, documents::DocumentKind::Quote, "2027-01-01")
            .await
            .unwrap(),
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
            let number = allocate(
                tx.conn(),
                org,
                documents::DocumentKind::Invoice,
                "2026-06-15",
            )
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
    w.numbers(w.org, documents::DocumentKind::Invoice, "2026-05-01", 2)
        .await;
    let lower = w
        .run(w.org, R::Owner, set_next(DocumentKind::Invoice, day, 2))
        .await;
    assert_eq!(lower, Err(would_reuse_number()));
    let zero = w
        .run(w.org, R::Owner, set_next(DocumentKind::Invoice, day, 0))
        .await;
    assert_eq!(zero, Err(would_reuse_number()));
    let same = w
        .run(w.org, R::Owner, set_next(DocumentKind::Invoice, day, 3))
        .await;
    assert_eq!(same.unwrap().version, 0);
    assert_eq!(
        w.allocate(w.org, documents::DocumentKind::Invoice, "2026-02-01")
            .await
            .unwrap(),
        "F-2026-0003"
    );
    w.run(w.org, R::Owner, set_next(DocumentKind::Invoice, day, 845))
        .await
        .unwrap();
    assert_eq!(
        w.allocate(w.org, documents::DocumentKind::Invoice, "2026-08-01")
            .await
            .unwrap(),
        "F-2026-0845"
    );
    let future = set_next(DocumentKind::Invoice, Some("2027-03-01"), 10);
    w.run(w.org, R::Admin, future).await.unwrap();
    assert_eq!(
        w.allocate(w.org, documents::DocumentKind::Invoice, "2026-09-01")
            .await
            .unwrap(),
        "F-2026-0846"
    );
    assert_eq!(
        w.allocate(w.org, documents::DocumentKind::Invoice, "2027-12-31")
            .await
            .unwrap(),
        "F-2027-0010"
    );
    let first = w
        .run(
            w.org,
            R::Owner,
            set_next(DocumentKind::Invoice, Some("2028-01-01"), 1),
        )
        .await;
    assert!(first.is_ok());
    assert_eq!(
        w.allocate(w.org, documents::DocumentKind::Invoice, "2028-01-01")
            .await
            .unwrap(),
        "F-2028-0001"
    );
    let max = set_next(DocumentKind::Invoice, Some("2029-01-01"), 2_147_483_647);
    w.run(w.org, R::Owner, max).await.unwrap();
    let huge = set_next(DocumentKind::Invoice, Some("2030-01-01"), 2_147_483_648);
    let huge = w.run(w.org, R::Owner, huge).await;
    assert_eq!(field_codes(huge), one("next", INVALID_NEXT));
    let bad = w
        .run(
            w.org,
            R::Owner,
            set_next(DocumentKind::Invoice, Some("2026-02-30"), 5),
        )
        .await;
    assert_eq!(field_codes(bad), one("period_date", INVALID_DATE));
    w.drop().await;
}

#[tokio::test]
async fn e6_set_next_without_a_date_targets_today() {
    let w = World::new().await;
    let (year, _, _) = w.today().await;
    let saved = w
        .run(w.org, R::Owner, set_next(DocumentKind::Quote, None, 500))
        .await;
    let next = format!("O-{year}-0500");
    let expected = view(
        DocumentKind::Quote,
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
        w.allocate(w.org, documents::DocumentKind::Quote, &date)
            .await
            .unwrap(),
        format!("O-{year}-0500")
    );
    w.drop().await;
}
