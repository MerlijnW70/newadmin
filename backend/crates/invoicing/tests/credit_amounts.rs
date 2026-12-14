#![cfg(test)]

use credit_world::{World, code, credit, fields, issue, line, s, two_lines};
use documents::{HeaderInput, TierInput, UpdateLine};
use serde_json::json;

#[path = "support/credit_world.rs"]
pub mod credit_world;

#[tokio::test]
async fn e1_a_full_credit_reverses_the_invoice() {
    let w = World::new().await;
    let invoice = w.issued(&two_lines()).await;
    assert_eq!(invoice.number.as_deref(), Some("F-2026-0001"));
    assert_eq!(invoice.totals.payable, "175.50");
    assert_eq!(
        (
            invoice.credited_total.as_deref(),
            invoice.open_total.as_deref()
        ),
        (Some("0.00"), Some("175.50"))
    );
    let draft = w.run(credit(&invoice)).await.unwrap();
    assert_eq!(
        (draft.kind, draft.status),
        (
            documents::DocumentKind::CreditNote,
            documents::DocumentStatus::Draft
        )
    );
    let quantities: Vec<_> = draft.lines.iter().map(|l| l.quantity.as_str()).collect();
    assert_eq!(quantities, ["-1", "-1"]);
    let kept: Vec<_> = draft
        .lines
        .iter()
        .map(|l| (l.position, l.description.as_str(), l.unit_price.as_str()))
        .collect();
    assert_eq!(kept, [(1, "Design", "100"), (2, "Print", "50")]);
    assert_eq!(draft.lines[1].vat, invoice.lines[1].vat);
    assert_eq!(draft.totals.payable, "-175.50");
    let related = serde_json::to_value(&draft.related).unwrap();
    let expected = json!({ "id": invoice.id, "kind": "invoice", "number": "F-2026-0001", "issue_date": "2026-03-02",
                           "relation": "credits" });
    assert_eq!(related, expected);
    assert_eq!(
        (draft.client_id, draft.number.clone()),
        (invoice.client_id, None)
    );
    assert!(draft.credit_notes.is_empty());
    assert_eq!((&draft.credited_total, &draft.open_total), (&None, &None));
    let unchanged = w.get(invoice.id).await;
    assert_eq!(unchanged.version, invoice.version);
    assert_eq!(
        unchanged.credit_notes[0].status,
        documents::DocumentStatus::Draft
    );
    assert_eq!(unchanged.credited_total.as_deref(), Some("0.00"));
    let issued = w.run(issue(&draft, "2026-03-02")).await.unwrap();
    assert_eq!(issued.number.as_deref(), Some("C-2026-0001"));
    assert_eq!(
        (issued.status, issued.due_date.clone()),
        (documents::DocumentStatus::Issued, None)
    );
    assert_eq!(issued.valid_until, None);
    let after = w.get(invoice.id).await;
    assert_eq!(after.credited_total.as_deref(), Some("-175.50"));
    assert_eq!(after.open_total.as_deref(), Some("0.00"));
    let entries = serde_json::to_value(&after.credit_notes).unwrap();
    let expected = json!([{ "id": draft.id, "number": "C-2026-0001", "status": "issued",
                            "payable": "-175.50" }]);
    assert_eq!(entries, expected);
    assert_eq!(after.version, invoice.version);
    let output = serde_json::to_value(&draft).unwrap();
    assert_eq!(
        w.audit("documents.credit_invoice").await[0]["output"],
        output
    );
    w.drop().await;
}

#[tokio::test]
async fn e1_credits_copy_the_header_and_tiers() {
    let w = World::new().await;
    let header = HeaderInput {
        locale: s("en"),
        discount_basis_points: Some(1000),
        notes: s("Order 7"),
        ..w.header()
    };
    let mut tiered = line("Paper", "1.00", 2100);
    tiered.quantity = "250".into();
    tiered.tiers = Some(vec![TierInput {
        from_quantity: "100".into(),
        unit_price: "0.90".into(),
    }]);
    let draft = w.draft("invoice", header, &[tiered]).await;
    let invoice = w.run(issue(&draft, "2026-03-02")).await.unwrap();
    let note = w.run(credit(&invoice)).await.unwrap();
    assert_eq!(note.locale, invoice.locale);
    assert_eq!(note.discount_basis_points, Some(1000));
    assert_eq!(note.notes.as_deref(), Some("Order 7"));
    assert_eq!(note.lines[0].tiers, invoice.lines[0].tiers);
    assert_eq!(note.lines[0].quantity, "-250");
    assert_eq!(note.lines[0].unit, invoice.lines[0].unit);
    assert_eq!(note.lines[0].kind, "item");
    assert_eq!(invoice.totals.payable, "245.03");
    assert_eq!(note.totals.payable, "-245.03");
    let second = w.run(credit(&invoice)).await.unwrap();
    assert_ne!(second.id, note.id);
    assert_eq!(w.get(invoice.id).await.credit_notes.len(), 2);
    w.drop().await;
}

#[tokio::test]
async fn e2_partial_credits_stay_within_the_invoice() {
    let w = World::new().await;
    let invoice = w.issued(&two_lines()).await;
    let partial = w.run(credit(&invoice)).await.unwrap();
    let partial = w.remove(&partial, 0).await;
    assert_eq!(partial.totals.payable, "-54.50");
    let issued = w.run(issue(&partial, "2026-03-03")).await.unwrap();
    assert_eq!(issued.number.as_deref(), Some("C-2026-0001"));
    let after = w.get(invoice.id).await;
    assert_eq!(after.credited_total.as_deref(), Some("-54.50"));
    assert_eq!(after.open_total.as_deref(), Some("121.00"));
    let full = w.run(credit(&invoice)).await.unwrap();
    assert_eq!(
        code(w.run(issue(&full, "2026-03-03")).await),
        "exceeds_invoice"
    );
    assert_eq!(w.counter("credit_note").await, Some(1));
    let positive = w.run(credit(&invoice)).await.unwrap();
    let update = UpdateLine {
        id: positive.id,
        expected_version: positive.version,
        line_id: positive.lines[0].id,
        line: line("Design", "100.00", 2100),
    };
    let positive = w.run(update).await.unwrap();
    assert_eq!(positive.totals.payable, "66.50");
    let result = w.run(issue(&positive, "2026-03-03")).await;
    assert_eq!(
        fields(result),
        [("totals.payable".into(), "positive_total")]
    );
    let empty = w.run(credit(&invoice)).await.unwrap();
    let empty = w.remove(&w.remove(&empty, 0).await, 0).await;
    let result = w.run(issue(&empty, "2026-03-03")).await;
    assert_eq!(fields(result), [("lines".into(), "empty_document")]);
    let rest = w.run(credit(&invoice)).await.unwrap();
    let rest = w.remove(&rest, 1).await;
    let rest = w.run(issue(&rest, "2026-03-03")).await.unwrap();
    assert_eq!(rest.number.as_deref(), Some("C-2026-0002"));
    let after = w.get(invoice.id).await;
    assert_eq!(after.open_total.as_deref(), Some("0.00"));
    assert_eq!(after.credit_notes.len(), 5);
    let late = w.run(issue(&w.get(full.id).await, "2026-03-02")).await;
    assert_eq!(code(late), "date_before_last_issued");
    w.drop().await;
}
