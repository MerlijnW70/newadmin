#![cfg(test)]

use commands::execute;
use documents::{AddLine, Document, MoveLine, RemoveLine, UpdateHeader, UpdateLine};
use issue_world::{World, code, complete, header, iban, issue, line, s};
use kernel::iban::format_iban_display;
use kernel::{Actor, ActorKind, MembershipRole as R};
use serde_json::json;

#[path = "support/issue_world.rs"]
pub mod issue_world;

#[tokio::test]
async fn e1_issuing_numbers_dates_and_freezes_the_parties() {
    let w = World::new().await;
    let client = w.client("Buyer Test BV").await;
    let draft = w.invoice(client).await;
    assert_eq!((draft.number.clone(), draft.seller.clone()), (None, None));
    let issued = w.run(issue(&draft, Some("2026-03-02"))).await.unwrap();
    assert_eq!(issued.number.as_deref(), Some("F-2026-0001"));
    assert_eq!(issued.status, "issued");
    assert_eq!(issued.version, draft.version + 1);
    assert_eq!(issued.issue_date.as_deref(), Some("2026-03-02"));
    assert_eq!(issued.due_date.as_deref(), Some("2026-03-16"));
    assert_eq!(issued.valid_until, None);
    assert_eq!(issued.totals.payable, "121.00");
    let issued_at = issued.issued_at.clone().unwrap();
    assert!(
        issued_at.len() == 27 && issued_at.ends_with('Z'),
        "{issued_at}"
    );
    let value = serde_json::to_value(&issued).unwrap();
    let expected_seller = json!({
        "legal_name": "Seller Test BV",
        "address": { "street": "Teststraat 1", "postal_code": "1234 AB",
                     "city": "Teststad", "country_code": "NL" },
        "vat_number": "NL123456789B01", "coc_number": "12345678",
        "iban": format_iban_display(&iban("NL", "ZZZZ0000000001")), "bic": "ZZZZNL2A",
        "email": "billing@example.test", "phone": "+31 20 123",
        "website": "https://example.test",
    });
    assert_eq!(value["seller"], expected_seller);
    let expected_buyer = json!({
        "name": "Buyer Test BV", "kind": "company",
        "address": { "street": "Klantweg 2", "postal_code": "5678 CD",
                     "city": "Klantdorp", "country_code": "NL" },
        "vat_number": "NL000000000B01", "coc_number": "87654321",
        "email": "buyer@example.test",
    });
    assert_eq!(value["buyer"], expected_buyer);
    let fetched = documents::get_document(w.db(), w.org, draft.id).await;
    assert_eq!(fetched.unwrap(), issued);
    let second = w.invoice(client).await;
    let second = w.run(issue(&second, Some("2026-03-02"))).await.unwrap();
    assert_eq!(second.number.as_deref(), Some("F-2026-0002"));
    let page = documents::list_documents(w.db(), w.org, Default::default()).await;
    let summary = page.unwrap().documents.remove(1);
    assert_eq!(summary.number.as_deref(), Some("F-2026-0001"));
    assert_eq!(summary.issue_date.as_deref(), Some("2026-03-02"));
    let audit = w.audit("documents.issue").await;
    let output = serde_json::to_value(&issued).unwrap();
    let input = json!({ "id": draft.id, "expected_version": draft.version,
                        "issue_date": "2026-03-02" });
    assert_eq!(
        audit[0],
        ("ok".into(), json!({ "input": input, "output": output }))
    );
    w.drop().await;
}

#[tokio::test]
async fn e4_issued_invoices_are_immutable() {
    let w = World::new().await;
    let client = w.client("Buyer Test BV").await;
    let draft = w.invoice(client).await;
    let issued = w.run(issue(&draft, Some("2026-03-02"))).await.unwrap();
    let (id, version, line_id) = (issued.id, issued.version, issued.lines[0].id);
    let add = AddLine {
        id,
        expected_version: version,
        line: line("1.00", None),
        position: None,
    };
    assert_eq!(code(w.run(add).await), "not_editable");
    let update = UpdateLine {
        id,
        expected_version: version,
        line_id,
        line: line("2.00", None),
    };
    assert_eq!(code(w.run(update).await), "not_editable");
    let remove = RemoveLine {
        id,
        expected_version: version,
        line_id,
    };
    assert_eq!(code(w.run(remove).await), "not_editable");
    let moved = MoveLine {
        id,
        expected_version: version,
        line_id,
        position: 1,
    };
    assert_eq!(code(w.run(moved).await), "not_editable");
    let header = UpdateHeader {
        id,
        expected_version: version,
        header: header(client),
    };
    assert_eq!(code(w.run(header).await), "not_editable");
    let again = w.run(issue(&issued, Some("2026-03-02"))).await;
    assert_eq!(code(again), "not_editable");
    assert_eq!(w.counter("invoice").await, Some(1));
    w.drop().await;
}

#[tokio::test]
async fn e5_snapshots_stay_frozen_after_issuing() {
    let w = World::new().await;
    let client = w.client("Buyer Test BV").await;
    let draft = w.invoice(client).await;
    let issued = w.run(issue(&draft, Some("2026-03-02"))).await.unwrap();
    let sql = "UPDATE clients SET name = 'Renamed BV', city = 'Elders' WHERE id = $1";
    let query = sqlx::query(sql).bind(client);
    query.execute(w.db().pool()).await.unwrap();
    let mut changed = complete();
    changed.legal_name = s("Other Seller BV");
    changed.iban = Some(iban("NL", "ZZZZ0000000002"));
    w.profile(changed).await;
    let fetched = documents::get_document(w.db(), w.org, issued.id).await;
    let fetched = fetched.unwrap();
    assert_eq!(
        (&fetched.seller, &fetched.buyer),
        (&issued.seller, &issued.buyer)
    );
    let seller = fetched.seller.unwrap();
    assert_eq!(seller.legal_name, "Seller Test BV");
    let shown = seller.iban.unwrap();
    let groups: Vec<&str> = shown.split(' ').collect();
    assert_eq!(groups.len(), 5, "{shown}");
    assert!(groups[..4].iter().all(|group| group.len() == 4), "{shown}");
    assert_eq!(shown.replace(' ', ""), iban("NL", "ZZZZ0000000001"));
    assert_eq!(fetched.buyer.unwrap().name, "Buyer Test BV");
    w.drop().await;
}

#[tokio::test]
async fn e8_concurrent_issues_get_distinct_numbers_and_one_version_wins() {
    let w = World::new().await;
    let client = w.client("Buyer Test BV").await;
    let mut drafts = Vec::new();
    for _ in 0..10 {
        drafts.push(w.invoice(client).await);
    }
    let actor = Actor {
        user_id: w.user,
        kind: ActorKind::Human,
    };
    let spawn = |document: &Document| {
        let (db, org, cmd) = (w.db().clone(), w.org, issue(document, Some("2026-03-02")));
        tokio::spawn(async move { execute(&db, actor, org, R::Owner, cmd).await })
    };
    let tasks: Vec<_> = drafts.iter().map(spawn).collect();
    let mut numbers = Vec::new();
    for task in tasks {
        numbers.push(task.await.unwrap().unwrap().number.unwrap());
    }
    numbers.sort();
    let expected: Vec<String> = (1..=10).map(|n| format!("F-2026-{n:04}")).collect();
    assert_eq!(numbers, expected);
    let raced = w.invoice(client).await;
    let tasks = [spawn(&raced), spawn(&raced)];
    let mut outcomes = Vec::new();
    for task in tasks {
        outcomes.push(task.await.unwrap().map(|document| document.number));
    }
    outcomes.sort_by_key(|outcome| outcome.is_err());
    assert_eq!(outcomes[0], Ok(Some("F-2026-0011".into())));
    assert_eq!(outcomes[1].clone().unwrap_err().code(), "stale_version");
    assert_eq!(w.counter("invoice").await, Some(11));
    w.drop().await;
}
