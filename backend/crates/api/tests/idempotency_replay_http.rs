#![cfg(test)]

use idempotency::{NO, World, invoice, payment, send};
use serde_json::json;
use std::time::Duration;
use tokio::time::timeout;

#[path = "support/idempotency.rs"]
pub mod idempotency;

const WAIT: Duration = Duration::from_secs(20);

#[tokio::test]
async fn r7_payments_record_replays_with_one_effect() {
    let w = World::new().await;
    let uri = w.payable().await;
    let first = w.pay(&uri, Some("pay-1"), "21.00").await;
    first.ok(201);
    assert_eq!(first.content_type.as_deref(), Some("application/json"));
    w.pay(&uri, Some("pay-1"), "21.00").await.replays(&first);
    let other = w.pay(&uri, Some("pay-1"), "22.00").await;
    other.fails(422, "idempotency_key_reused");
    let moved = format!("{uri}?note=x");
    let moved = w.pay(&moved, Some("pay-1"), "21.00").await;
    moved.fails(422, "idempotency_key_reused");
    assert_eq!(w.payments().await, 1);
    w.completed("pay-1", "payments.record", 201).await;
    w.drop().await;
}

#[tokio::test]
async fn r7_documents_issue_replays_with_one_effect_and_stored_errors() {
    let w = World::new().await;
    let ann = &w.ann;
    let profile = json!({ "version": 1, "profile": {
        "legal_name": "Fictional Seller BV",
        "address": { "street": "Teststraat 1", "postal_code": "1234 AB", "city": "Teststad" },
        "vat_number": "NL123456789B01",
        "coc_number": "12345678",
        "iban": "BE68539007547034",
    }});
    let saved = ann.go("PUT", "/api/v1/organization/profile", None, profile);
    saved.await.ok(200);
    let id = invoice(w.db(), &ann.org, false).await;
    let uri = format!("/api/v1/documents/{id}");
    let version = ann.go("GET", &uri, None, NO).await.ok(200)["version"].clone();
    let body = json!({ "version": version, "issue_date": "2026-03-02" });
    let issue = format!("{uri}/issue");
    let first = ann.go("POST", &issue, Some("issue-1"), body.clone()).await;
    assert_eq!(first.ok(200)["number"], "F-2026-0001");
    let again = ann.go("POST", &issue, Some("issue-1"), body.clone()).await;
    again.replays(&first);
    let late = ann.go("POST", &issue, Some("issue-2"), body.clone()).await;
    assert_eq!(late.status, 409, "{}", late.text);
    ann.go("POST", &issue, Some("issue-2"), body)
        .await
        .replays(&late);
    let issued = "SELECT count(*) FROM audit_log WHERE command = 'documents.issue' \
                  AND outcome = 'ok'";
    assert_eq!(w.count(issued).await, 1);
    assert_eq!(w.keys().await, 2);
    w.completed("issue-1", "documents.issue", 200).await;
    let draft = invoice(w.db(), &ann.org, false).await;
    let sql = "SELECT id::text FROM document_lines WHERE document_id = $1::uuid";
    let query = sqlx::query_scalar(sql).bind(&draft);
    let line: String = query.fetch_one(w.db().pool()).await.unwrap();
    let remove = format!("/api/v1/documents/{draft}/lines/{line}?version=1");
    let removed = ann.go("DELETE", &remove, Some("delete-1"), NO).await;
    assert_eq!(removed.ok(200)["lines"], json!([]));
    let again = ann.go("DELETE", &remove, Some("delete-1"), NO).await;
    again.replays(&removed);
    let stale = remove.replace("=1", "=2");
    let stale = ann.go("DELETE", &stale, Some("delete-1"), NO).await;
    stale.fails(422, "idempotency_key_reused");
    let missing = remove.replace(&draft, "00000000-0000-0000-0000-000000000009");
    let absent = ann.go("DELETE", &missing, Some("missing"), NO).await;
    absent.fails(404, "not_found");
    let again = ann.go("DELETE", &missing, Some("missing"), NO).await;
    again.replays(&absent);
    w.drop().await;
}

#[tokio::test]
async fn r7_e1_a_parallel_duplicate_is_in_progress_and_the_retry_replays() {
    let w = World::new().await;
    let uri = w.payable().await;
    let mut lock = w.db().pool().begin().await.unwrap();
    let sql = "SELECT id FROM documents FOR UPDATE";
    sqlx::query(sql).execute(&mut *lock).await.unwrap();
    let body = payment("5.00").to_string();
    let request = w.ann.request("POST", &uri, Some(b"slow"), &body);
    let app = w.ann.app.clone();
    let mut slow = tokio::spawn(async move { send(&app, request).await });
    let gave_up = timeout(Duration::from_millis(300), &mut slow).await;
    assert!(gave_up.is_err());
    assert_eq!(w.keys().await, 1);
    let duplicate = w.pay(&uri, Some("slow"), "5.00").await;
    duplicate.fails(409, "idempotency_in_progress");
    let other = w.pay(&uri, Some("slow"), "6.00").await;
    other.fails(422, "idempotency_key_reused");
    lock.commit().await.unwrap();
    let first = timeout(WAIT, slow).await.unwrap().unwrap();
    first.ok(201);
    w.pay(&uri, Some("slow"), "5.00").await.replays(&first);
    assert_eq!(w.payments().await, 1);
    w.drop().await;
}

#[tokio::test]
async fn r7_without_a_header_requests_behave_as_today() {
    let w = World::new().await;
    let uri = w.payable().await;
    let first = w.pay(&uri, None, "1.00").await;
    let second = w.pay(&uri, None, "1.00").await;
    assert_ne!(first.ok(201)["id"], second.ok(201)["id"]);
    assert_eq!(w.payments().await, 2);
    assert_eq!(w.keys().await, 0);
    w.drop().await;
}
