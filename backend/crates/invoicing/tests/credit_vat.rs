#![cfg(test)]

use credit_world::{World, code, credit, fields, issue, line};
use documents::{Document, LineInput, LineVat, UpdateLine};

#[path = "support/credit_world.rs"]
pub mod credit_world;

fn rated(price: &str, category: &str, basis_points: u32) -> LineInput {
    LineInput {
        quantity: "-1".into(),
        vat: LineVat {
            category: category.into(),
            basis_points,
        },
        ..line("Work", price, basis_points)
    }
}

fn mixed() -> [LineInput; 2] {
    let mut zero = line("Export", "100.00", 0);
    zero.vat.category = "Z".into();
    [line("Design", "100.00", 2100), zero]
}

async fn note(w: &World, invoice: &Document, lines: &[LineInput]) -> Document {
    let mut draft = w.run(credit(invoice)).await.unwrap();
    while draft.lines.len() > 1 {
        draft = w.remove(&draft, 1).await;
    }
    for (index, wanted) in lines.iter().enumerate() {
        if index == 0 {
            let update = UpdateLine {
                id: draft.id,
                expected_version: draft.version,
                line_id: draft.lines[0].id,
                line: wanted.clone(),
            };
            draft = w.run(update).await.unwrap();
        } else {
            let add = documents::AddLine {
                id: draft.id,
                expected_version: draft.version,
                line: wanted.clone(),
                position: None,
            };
            draft = w.run(add).await.unwrap();
        }
    }
    draft
}

#[tokio::test]
async fn e4_each_vat_group_stays_within_the_invoice() {
    let w = World::new().await;
    let invoice = w.issued(&mixed()).await;
    assert_eq!(invoice.totals.payable, "221.00");
    let over = note(&w, &invoice, &[rated("182.64", "S", 2100)]).await;
    assert_eq!(over.totals.payable, "-220.99");
    let refused = w.run(issue(&over, "2026-03-02")).await;
    assert_eq!(code(refused), "credit_exceeds_vat_group");
    let unknown = note(&w, &invoice, &[rated("1.00", "S", 900)]).await;
    let refused = w.run(issue(&unknown, "2026-03-02")).await;
    assert_eq!(
        fields(refused),
        [("lines".into(), "credit_vat_group_unknown")]
    );
    assert_eq!(w.counter("credit_note").await, None);
    let both = [rated("100.00", "S", 2100), rated("100.00", "Z", 0)];
    let full = note(&w, &invoice, &both).await;
    let full = w.run(issue(&full, "2026-03-02")).await.unwrap();
    assert_eq!(full.number.as_deref(), Some("C-2026-0001"));
    let cent = note(&w, &invoice, &[rated("0.01", "S", 2100)]).await;
    let refused = w.run(issue(&cent, "2026-03-02")).await;
    assert_eq!(code(refused), "exceeds_invoice");
    assert_eq!(w.counter("credit_note").await, Some(1));
    w.drop().await;
}

#[tokio::test]
async fn e4_earlier_credit_notes_count_per_vat_group() {
    let w = World::new().await;
    let invoice = w.issued(&mixed()).await;
    let first = note(&w, &invoice, &[rated("100.00", "S", 2100)]).await;
    w.run(issue(&first, "2026-03-02")).await.unwrap();
    let cent = note(&w, &invoice, &[rated("0.01", "S", 2100)]).await;
    let refused = w.run(issue(&cent, "2026-03-02")).await;
    assert_eq!(code(refused), "credit_exceeds_vat_group");
    let zero = note(&w, &invoice, &[rated("100.00", "Z", 0)]).await;
    let zero = w.run(issue(&zero, "2026-03-02")).await.unwrap();
    assert_eq!(zero.number.as_deref(), Some("C-2026-0002"));
    w.drop().await;
}

#[tokio::test]
async fn e5_a_credit_note_is_not_dated_before_its_invoice() {
    let w = World::new().await;
    let draft = w.draft("invoice", w.header(), &mixed()).await;
    let invoice = w.run(issue(&draft, "2026-12-10")).await.unwrap();
    let note = w.run(credit(&invoice)).await.unwrap();
    let early = w.run(issue(&note, "2026-12-09")).await;
    assert_eq!(
        fields(early),
        [("issue_date".into(), "credit_before_invoice")]
    );
    let same = w.run(issue(&note, "2026-12-10")).await.unwrap();
    assert_eq!(same.issue_date.as_deref(), Some("2026-12-10"));
    w.drop().await;
}

#[tokio::test]
async fn e3_a_number_an_invoice_has_is_taken() {
    let w = World::new().await;
    let sql = "INSERT INTO number_series (organization_id, kind, template, reset) \
               VALUES ($1, 'credit_note', 'F-{YYYY}-{SEQ:4}', 'yearly')";
    let query = sqlx::query(sql).bind(w.org.as_uuid());
    query.execute(w.db().pool()).await.unwrap();
    let invoice = w.issued(&mixed()).await;
    assert_eq!(invoice.number.as_deref(), Some("F-2026-0001"));
    let draft = w.run(credit(&invoice)).await.unwrap();
    let refused = w.run(issue(&draft, "2026-03-02")).await;
    assert_eq!(code(refused), "number_taken");
    let after = w.get(draft.id).await;
    assert_eq!(
        (after.status, after.number),
        (documents::DocumentStatus::Draft, None)
    );
    assert_eq!(after.version, draft.version);
    assert_eq!(w.counter("credit_note").await, None);
    w.drop().await;
}
