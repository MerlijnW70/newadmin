#![cfg(test)]

use kernel::MembershipRole as R;
use proposals::apply::{error_message, public_message};
use proposals::{CreateProposal, Proposal, get_proposal, settle};
use serde_json::json;
use support::{World, client_update, payment, step};

pub mod support;

fn state(proposal: &Proposal) -> (&str, &str) {
    (proposal.status.as_str(), proposal.approval.as_str())
}

const APPLIED: (&str, &str) = ("applied", "auto_approved");
const HELD: (&str, &str) = ("pending", "pending_review");

#[tokio::test]
async fn e3_the_amounts_of_a_proposal_add_up_against_the_maximum() {
    let w = World::new().await;
    let invoice = w.invoice().await;
    w.set_policy(&[(
        "payments.record",
        "autonomous",
        Some("100.00"),
        Some("1000.00"),
    )])
    .await;
    let twice = vec![payment(&invoice, "60.00"), payment(&invoice, "60.00")];
    let held = w.settled(twice).await;
    assert_eq!(state(&held), HELD);
    assert_eq!(w.count("payments").await, 0);
    let once = w.settled(vec![payment(&invoice, "100.00")]).await;
    assert_eq!(state(&once), APPLIED);
    assert_eq!(w.count("payments").await, 1);
    w.drop().await;
}

#[tokio::test]
async fn e4_the_daily_limit_counts_earlier_automatic_payments() {
    let w = World::new().await;
    let invoice = w.invoice().await;
    w.set_policy(&[("payments.record", "autonomous", Some("100.00"), None)])
        .await;
    let first = w.settled(vec![payment(&invoice, "100.00")]).await;
    assert_eq!(state(&first), APPLIED);
    let second = w.settled(vec![payment(&invoice, "50.00")]).await;
    assert_eq!(state(&second), HELD);
    w.set_policy(&[(
        "payments.record",
        "autonomous",
        Some("100.00"),
        Some("500.00"),
    )])
    .await;
    let third = w.settled(vec![payment(&invoice, "50.00")]).await;
    assert_eq!(state(&third), APPLIED);
    for _ in 0..3 {
        let more = w.settled(vec![payment(&invoice, "100.00")]).await;
        assert_eq!(state(&more), APPLIED);
    }
    let full = w.settled(vec![payment(&invoice, "50.00")]).await;
    assert_eq!(state(&full), APPLIED);
    let beyond = w.settled(vec![payment(&invoice, "0.01")]).await;
    assert_eq!(state(&beyond), HELD);
    let sql = "UPDATE ai_proposals SET decided_at = now() - interval '25 hours' \
               WHERE approval = 'auto_approved' AND id <> $1";
    let query = sqlx::query(sql).bind(full.id);
    query.execute(w.db().pool()).await.unwrap();
    let later = w.settled(vec![payment(&invoice, "100.00")]).await;
    assert_eq!(state(&later), APPLIED);
    assert_eq!(w.count("payments").await, 7);
    w.drop().await;
}

#[tokio::test]
async fn e4_a_reference_amount_counts_by_its_output() {
    let w = World::new().await;
    let invoice = w.invoice().await;
    w.set_policy(&[("payments.record", "autonomous", None, Some("100.00"))])
        .await;
    let first = payment(&invoice, "60.00");
    let mut chained = payment(&invoice, "x");
    chained.input["amount"] = json!({ "$step": 0, "$pointer": "/amount" });
    let held = w.settled(vec![first.clone(), chained.clone()]).await;
    assert_eq!(state(&held), HELD);
    w.set_policy(&[("payments.record", "autonomous", None, None)])
        .await;
    let applied = w.settled(vec![first, chained]).await;
    assert_eq!(state(&applied), APPLIED);
    w.set_policy(&[("payments.record", "autonomous", None, Some("120.01"))])
        .await;
    let held = w.settled(vec![payment(&invoice, "0.02")]).await;
    assert_eq!(state(&held), HELD);
    let fits = w.settled(vec![payment(&invoice, "0.01")]).await;
    assert_eq!(state(&fits), APPLIED);
    w.drop().await;
}

#[tokio::test]
async fn e5_a_recipient_change_waits_while_other_fields_apply() {
    let w = World::new().await;
    let client = w.client().await;
    w.set_policy(&[("clients.update", "autonomous", None, None)])
        .await;
    let phone = client_update(
        &client,
        "bakery@example.com",
        "+32 2 111 11 11",
        "Fresh bread",
    );
    let applied = w.settled(vec![phone]).await;
    assert_eq!(state(&applied), APPLIED);
    let stored = w.text("SELECT notes || ' ' || version FROM clients").await;
    assert_eq!(stored, "Fresh bread 2");
    let mut email = client_update(&client, "eve@example.com", "+32 2 111 11 11", "Fresh bread");
    email.input["expected_version"] = json!(2);
    let held = w.settled(vec![email]).await;
    assert_eq!(state(&held), HELD);
    let email = w.text("SELECT email::text FROM clients").await;
    assert_eq!(email, "bakery@example.com");
    w.drop().await;
}

#[tokio::test]
async fn r2_an_untrusted_proposal_waits_whatever_the_policy() {
    let w = World::new().await;
    w.set_policy(&[("clients.create", "autonomous", None, None)])
        .await;
    let client = step(
        "clients.create",
        json!({ "input": { "kind": "company", "name": "Fictional Mill BV" } }),
    );
    let cmd = CreateProposal {
        summary: "Add a mill".into(),
        steps: vec![client.clone()],
        untrusted: true,
        ..Default::default()
    };
    let created = w.run(w.owner, R::Owner, cmd).await.unwrap();
    assert!(created.untrusted);
    let settled = settle(w.db(), w.owner, w.org, R::Owner, created.id)
        .await
        .unwrap();
    assert_eq!(state(&settled), HELD);
    assert!(
        get_proposal(w.db(), w.org, created.id)
            .await
            .unwrap()
            .untrusted
    );
    let trusted = w.settled(vec![client]).await;
    assert_eq!(state(&trusted), APPLIED);
    assert!(!trusted.untrusted);
    assert_eq!(w.count("clients").await, 1);
    w.drop().await;
}

#[tokio::test]
async fn e7_an_internal_error_is_stored_as_the_public_text() {
    let w = World::new().await;
    let invoice = w.invoice().await;
    let sql = "CREATE FUNCTION fictional_fault() RETURNS trigger LANGUAGE plpgsql AS $$ \
               BEGIN RAISE EXCEPTION 'fictional secret detail' USING ERRCODE = 'XX000'; END; $$";
    sqlx::query(sql).execute(w.db().pool()).await.unwrap();
    let sql = "CREATE TRIGGER fictional_fault BEFORE INSERT ON payments \
               FOR EACH ROW EXECUTE FUNCTION fictional_fault()";
    sqlx::query(sql).execute(w.db().pool()).await.unwrap();
    w.set_policy(&[("payments.record", "autonomous", None, None)])
        .await;
    let failed = w.settled(vec![payment(&invoice, "10.00")]).await;
    assert_eq!(failed.status, "failed");
    assert_eq!(failed.error_code.as_deref(), Some("internal"));
    assert_eq!(
        failed.error_message.as_deref(),
        Some("Internal server error")
    );
    let stored = w.text("SELECT error_message FROM ai_proposals").await;
    assert!(!stored.contains("secret"), "{stored}");
    w.drop().await;
}

#[test]
fn r5_public_messages_hide_internal_detail_and_are_cut() {
    let internal = kernel::AppError::Internal("fictional secret detail".into());
    assert_eq!(public_message(&internal), "Internal server error");
    assert_eq!(error_message(&internal), "Internal server error");
    let long = kernel::AppError::BadRequest {
        code: kernel::Code::new("x"),
        message: "é".repeat(600),
    };
    assert_eq!(error_message(&long).chars().count(), 500);
    assert_eq!(
        error_message(&kernel::AppError::NotFound),
        "Resource not found"
    );
}
