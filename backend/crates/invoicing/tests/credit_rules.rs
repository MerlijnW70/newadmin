#![cfg(test)]

use commands::batch::PERMISSION_DENIED;
use commands::{Command, execute};
use credit_world::{World, code, complete, credit, fields, iban, issue, s, two_lines};
use documents::Document;
use invoicing::CreditInvoice;
use kernel::iban::format_iban_display;
use kernel::{Actor, ActorKind, AppError, MembershipRole as R, Permission};
use sqlx::types::Uuid;

#[path = "support/credit_world.rs"]
pub mod credit_world;

#[tokio::test]
async fn e3_only_issued_invoices_are_credited() {
    let w = World::new().await;
    let draft = w.draft("invoice", w.header(), &two_lines()).await;
    assert_eq!(code(w.run(credit(&draft)).await), "invalid_transition");
    let quote = w.draft("quote", w.header(), &two_lines()).await;
    assert_eq!(code(w.run(credit(&quote)).await), "invalid_transition");
    let invoice = w.issued(&two_lines()).await;
    let stale = CreditInvoice {
        expected_version: invoice.version - 1,
        ..credit(&invoice)
    };
    assert_eq!(code(w.run(stale).await), "stale_version");
    let ghost = CreditInvoice {
        id: Uuid::new_v4(),
        ..credit(&invoice)
    };
    assert_eq!(w.run(ghost).await.unwrap_err(), AppError::NotFound);
    let denied = AppError::Denied {
        code: PERMISSION_DENIED,
    };
    assert_eq!(w.run_as(R::Member, credit(&invoice)).await, Err(denied));
    let note = w.run_as(R::Bookkeeper, credit(&invoice)).await.unwrap();
    assert_eq!(CreditInvoice::NAME, "documents.credit_invoice");
    assert_eq!(CreditInvoice::PERMISSION, Permission::InvoicesIssue);
    let again = w.run(issue(&note, "2026-03-02")).await.unwrap();
    assert_eq!(code(w.run(credit(&again)).await), "invalid_transition");
    assert_eq!(w.get(invoice.id).await.version, invoice.version);
    w.drop().await;
}

#[tokio::test]
async fn e4_credit_notes_carry_the_invoice_snapshots() {
    let w = World::new().await;
    let invoice = w.issued(&two_lines()).await;
    let sql = "UPDATE clients SET name = 'Renamed BV' WHERE id = $1";
    let query = sqlx::query(sql).bind(w.client);
    query.execute(w.db().pool()).await.unwrap();
    let mut changed = complete();
    changed.legal_name = s("Other Seller BV");
    w.profile(changed).await;
    let draft = w.run(credit(&invoice)).await.unwrap();
    let mut partial = complete();
    partial.iban = None;
    w.profile(partial).await;
    let refused = w.run(issue(&draft, "2026-03-02")).await;
    assert_eq!(fields(refused), [("profile.iban".into(), "required")]);
    let mut changed = complete();
    changed.legal_name = s("Other Seller BV");
    w.profile(changed).await;
    let issued = w.run(issue(&draft, "2026-03-02")).await.unwrap();
    assert_eq!(issued.buyer.as_ref().unwrap().name, "Buyer Test BV");
    assert_eq!(
        (&issued.seller, &issued.buyer),
        (&invoice.seller, &invoice.buyer)
    );
    let shown = issued.seller.unwrap().iban.unwrap();
    assert_eq!(shown, format_iban_display(&iban("ZZZZ0000000001")));
    w.drop().await;
}

#[tokio::test]
async fn e7_concurrent_credit_issues_cannot_both_pass() {
    let w = World::new().await;
    let invoice = w.issued(&two_lines()).await;
    let mut drafts = Vec::new();
    for _ in 0..2 {
        let draft = w.run(credit(&invoice)).await.unwrap();
        drafts.push(w.remove(&draft, 1).await);
    }
    let actor = Actor {
        user_id: w.user,
        kind: ActorKind::Human,
    };
    let spawn = |document: &Document| {
        let (db, org, cmd) = (w.db().clone(), w.org, issue(document, "2026-03-02"));
        tokio::spawn(async move { execute(&db, actor, org, R::Owner, cmd).await })
    };
    let tasks: Vec<_> = drafts.iter().map(spawn).collect();
    let mut outcomes = Vec::new();
    for task in tasks {
        outcomes.push(task.await.unwrap().map(|document| document.number));
    }
    outcomes.sort_by_key(|outcome| outcome.is_err());
    assert_eq!(outcomes[0], Ok(Some("C-2026-0001".into())));
    assert_eq!(outcomes[1].clone().unwrap_err().code(), "exceeds_invoice");
    let after = w.get(invoice.id).await;
    assert_eq!(after.open_total.as_deref(), Some("54.50"));
    assert_eq!(w.counter("credit_note").await, Some(1));
    w.drop().await;
}

#[tokio::test]
async fn r1_a_credit_note_always_references_an_invoice() {
    let w = World::new().await;
    let pool = w.db().pool();
    let insert = |relation: Option<&'static str>, related: Option<Uuid>| {
        sqlx::query(
            "INSERT INTO documents (organization_id, kind, client_id, locale, relation, \
             related_document_id) VALUES ($1, 'credit_note', $2, 'nl', $3, $4)",
        )
        .bind(w.org.as_uuid())
        .bind(w.client)
        .bind(relation)
        .bind(related)
    };
    let constraint = |error: sqlx::Error| {
        let sqlx::Error::Database(error) = error else {
            unreachable!()
        };
        error.constraint().map(String::from)
    };
    let bare = insert(None, None).execute(pool).await.unwrap_err();
    let expected = Some("documents_credit_note_relation_check".to_string());
    assert_eq!(constraint(bare), expected);
    let invoice = w.issued(&two_lines()).await;
    let half = insert(Some("credits"), None)
        .execute(pool)
        .await
        .unwrap_err();
    assert_eq!(
        constraint(half),
        Some("documents_relation_pair_check".into())
    );
    let wrong = insert(Some("converted_from"), Some(invoice.id));
    assert_eq!(constraint(wrong.execute(pool).await.unwrap_err()), expected);
    insert(Some("credits"), Some(invoice.id))
        .execute(pool)
        .await
        .unwrap();
    w.drop().await;
}
