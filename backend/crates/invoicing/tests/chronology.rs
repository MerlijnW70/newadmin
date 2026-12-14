#![cfg(test)]

use std::time::Duration;

use commands::execute;
use documents::Document;
use documents::DocumentKind;
use invoicing::CreditInvoice;
use issue_world::{World, code, issue};
use kernel::{Actor, ActorKind, AppResult, MembershipRole as R};
use numbering::lock_series;
use sqlx::PgPool;
use sqlx::types::Uuid;

#[path = "support/issue_world.rs"]
pub mod issue_world;

async fn waiting(pool: &PgPool) -> i64 {
    let sql = "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND NOT granted \
               AND database = (SELECT oid FROM pg_database WHERE datname = current_database())";
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

async fn until_waiting(pool: &PgPool, count: i64) {
    for _ in 0..500 {
        if waiting(pool).await == count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(waiting(pool).await, count);
}

async fn issued(w: &World) -> Vec<(String, String)> {
    let sql = "SELECT number, to_char(issue_date, 'YYYY-MM-DD') FROM documents \
               WHERE status <> 'draft' ORDER BY number";
    sqlx::query_as(sql).fetch_all(w.db().pool()).await.unwrap()
}

fn spawn(
    w: &World,
    document: &Document,
    date: &str,
) -> tokio::task::JoinHandle<AppResult<Document>> {
    let actor = Actor {
        user_id: w.user,
        kind: ActorKind::Human,
    };
    let (db, org, cmd) = (w.db().clone(), w.org, issue(document, Some(date)));
    tokio::spawn(async move { execute(&db, actor, org, R::Owner, cmd).await })
}

#[tokio::test]
async fn e1_concurrent_issues_never_give_an_earlier_date_a_higher_number() {
    let w = World::new().await;
    let client = w.client("Buyer BV").await;
    let later = w.invoice(client).await;
    let earlier = w.invoice(client).await;
    let pool = w.db().pool();
    let mut holder = w.db().tenant_tx(w.org).await.unwrap();
    lock_series(holder.conn(), w.org, DocumentKind::CreditNote)
        .await
        .unwrap();
    let first = spawn(&w, &later, "2026-12-12");
    until_waiting(pool, 1).await;
    let second = spawn(&w, &earlier, "2026-12-10");
    until_waiting(pool, 2).await;
    assert!(issued(&w).await.is_empty());
    holder.commit().await.unwrap();
    let first = first.await.unwrap().unwrap();
    assert_eq!(first.number.as_deref(), Some("F-2026-0001"));
    let second = second.await.unwrap();
    assert_eq!(code(second), "date_before_last_issued");
    let expected = vec![("F-2026-0001".to_string(), "2026-12-12".to_string())];
    assert_eq!(issued(&w).await, expected);
    assert_eq!(w.counter("invoice").await, Some(1));
    w.drop().await;
}

#[tokio::test]
async fn e2_imported_documents_count_for_chronology() {
    let w = World::new().await;
    let client = w.client("Buyer BV").await;
    let sql = "INSERT INTO documents (organization_id, kind, client_id, locale, status, number, \
               issue_date, seller, buyer) VALUES ($1, 'invoice', $2, 'nl', 'imported', \
               'F-2026-0050', '2026-12-11', '{}', '{}')";
    let query = sqlx::query(sql).bind(w.org.as_uuid()).bind(client);
    query.execute(w.db().pool()).await.unwrap();
    let sql = "INSERT INTO number_counters (organization_id, kind, period, last_value) \
               VALUES ($1, 'invoice', '2026', 50)";
    let query = sqlx::query(sql).bind(w.org.as_uuid());
    query.execute(w.db().pool()).await.unwrap();
    let draft = w.invoice(client).await;
    let early = w.run(issue(&draft, Some("2026-11-01"))).await;
    assert_eq!(code(early), "date_before_last_issued");
    let same = w.run(issue(&draft, Some("2026-12-11"))).await.unwrap();
    assert_eq!(same.number.as_deref(), Some("F-2026-0051"));
    w.drop().await;
}

#[tokio::test]
async fn credit_notes_share_the_chronology_of_invoices() {
    let w = World::new().await;
    let client = w.client("Buyer BV").await;
    let invoice = w.invoice(client).await;
    let invoice = w.run(issue(&invoice, Some("2026-12-01"))).await.unwrap();
    let credit = CreditInvoice {
        id: invoice.id,
        expected_version: invoice.version,
    };
    let note = w.run(credit).await.unwrap();
    let later = w.invoice(client).await;
    w.run(issue(&later, Some("2026-12-05"))).await.unwrap();
    let early = w.run(issue(&note, Some("2026-12-03"))).await;
    assert_eq!(code(early), "date_before_last_issued");
    let quote = w
        .draft("quote", client, &[issue_world::line("10.00", None)])
        .await;
    let sent = invoicing::SendQuote {
        id: quote.id,
        expected_version: quote.version,
        issue_date: Some("2026-12-02".into()),
        valid_days: None,
    };
    let sent = w.run(sent).await.unwrap();
    assert_eq!(sent.number.as_deref(), Some("O-2026-0001"));
    let note = w.run(issue(&note, Some("2026-12-05"))).await.unwrap();
    assert_eq!(note.number.as_deref(), Some("C-2026-0001"));
    w.drop().await;
}

async fn force_issue(w: &World, id: Uuid, kind: &str, date: &str) -> Result<(), String> {
    let status = if kind == "quote" { "sent" } else { "issued" };
    let mut conn = w.db().pool().acquire().await.unwrap();
    let frozen = documents::freeze(&mut conn, id).await.unwrap();
    let sql = "UPDATE documents SET status = $2, number = $3, issue_date = $4::date, \
               seller = '{}', buyer = '{}', frozen_totals = $5 WHERE id = $1";
    let number = format!("{kind}-{date}");
    let query = sqlx::query(sql)
        .bind(id)
        .bind(status)
        .bind(number)
        .bind(date)
        .bind(frozen);
    match query.execute(&mut *conn).await {
        Ok(_) => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

#[tokio::test]
async fn e7_the_database_refuses_a_backdated_issue() {
    let w = World::new().await;
    let client = w.client("Buyer BV").await;
    let invoice = w.invoice(client).await;
    w.run(issue(&invoice, Some("2026-12-10"))).await.unwrap();
    let draft = w.invoice(client).await;
    let refused = force_issue(&w, draft.id, "invoice", "2026-12-09").await;
    let message = refused.unwrap_err();
    assert!(
        message.contains("is dated before the last issued document"),
        "{message}"
    );
    let quote = w
        .draft("quote", client, &[issue_world::line("10.00", None)])
        .await;
    assert_eq!(
        force_issue(&w, quote.id, "quote", "2026-12-01").await,
        Ok(())
    );
    let early = w
        .draft("quote", client, &[issue_world::line("10.00", None)])
        .await;
    assert!(
        force_issue(&w, early.id, "quote", "2026-11-30")
            .await
            .is_err()
    );
    assert_eq!(
        force_issue(&w, draft.id, "invoice", "2026-12-10").await,
        Ok(())
    );
    w.drop().await;
}
