#![cfg(test)]

use kernel::{AppError, MembershipRole as R};
use proposal_world::{World, client_step, code, create, reject, step, update};
use proposals::{AcknowledgeProposal, UpdateAutonomy, apply_proposal, get_proposal, settle};
use serde_json::{Value, json};
use sqlx::types::Uuid;

#[path = "support/proposal_world.rs"]
pub mod proposal_world;

#[tokio::test]
async fn update_from_failed_returns_to_pending_and_clears_outputs_and_errors() {
    let w = World::new().await;
    let bad = step(
        "clients.create",
        json!({ "input": { "kind": "company", "name": "" } }),
    );
    let proposal = w
        .run(create("Will fail", vec![client_step("A"), bad]))
        .await
        .unwrap();
    let failed = apply_proposal(w.db(), w.user, w.org, R::Owner, proposal.id, 1).await;
    let failed = failed.unwrap();
    assert_eq!((failed.status.as_str(), failed.version), ("failed", 2));
    assert_eq!(failed.failed_step, Some(1));
    sqlx::query("UPDATE ai_proposal_steps SET output = '{\"id\": 1}' WHERE proposal_id = $1")
        .bind(proposal.id)
        .execute(w.db().pool())
        .await
        .unwrap();
    let steps = vec![client_step("C"), client_step("D")];
    let updated = w.run(update(&failed, " Fixed ", steps)).await.unwrap();
    assert_eq!(updated.status, "pending");
    assert_eq!(updated.version, 3);
    assert_eq!(updated.summary, "Fixed");
    assert_eq!(updated.failed_step, None);
    assert_eq!(updated.error_code, None);
    assert_eq!(updated.error_message, None);
    let names: Vec<&Value> = updated
        .steps
        .iter()
        .map(|s| &s.input["input"]["name"])
        .collect();
    assert_eq!(names, [&json!("C"), &json!("D")]);
    assert!(updated.steps.iter().all(|s| s.output.is_none()));
    let again = w
        .run(update(&updated, "Once more", vec![client_step("E")]))
        .await
        .unwrap();
    assert_eq!((again.version, again.steps.len()), (4, 1));
    let audit = w.audit().await;
    let last = &audit[audit.len() - 1];
    assert_eq!(last.0, "ai.update_proposal");
    let output = serde_json::to_value(&again).unwrap();
    assert_eq!(last.3["output"], output);
    w.drop().await;
}

#[tokio::test]
async fn reject_then_update_is_not_open() {
    let w = World::new().await;
    let proposal = w.create("Reject me").await;
    let rejected = w.run(reject(proposal.id, 1)).await.unwrap();
    assert_eq!(
        (rejected.status.as_str(), rejected.version),
        ("rejected", 2)
    );
    assert_eq!(rejected.decided_by, Some(w.user));
    assert!(rejected.decided_at.is_some());
    let changed = w
        .run(update(&rejected, "Again", vec![client_step("B")]))
        .await;
    assert_eq!(code(changed), "proposal_not_open");
    assert_eq!(
        code(w.run(reject(proposal.id, 2)).await),
        "proposal_not_open"
    );
    let applied = apply_proposal(w.db(), w.user, w.org, R::Owner, proposal.id, 2).await;
    assert_eq!(code(applied), "proposal_not_open");
    let stored = get_proposal(w.db(), w.org, proposal.id).await.unwrap();
    assert_eq!(stored, rejected);
    let audit = w.audit().await;
    let output = serde_json::to_value(&rejected).unwrap();
    assert_eq!(audit[1].0, "ai.reject_proposal");
    assert_eq!(audit[1].3["output"], output);
    w.drop().await;
}

#[tokio::test]
async fn a_wrong_version_is_stale() {
    let w = World::new().await;
    let proposal = w.create("Stale").await;
    let mut stale = update(&proposal, "New", vec![client_step("B")]);
    stale.expected_version = 2;
    assert_eq!(code(w.run(stale).await), "stale_version");
    assert_eq!(code(w.run(reject(proposal.id, 0)).await), "stale_version");
    let applied = apply_proposal(w.db(), w.user, w.org, R::Owner, proposal.id, 3).await;
    assert_eq!(code(applied), "stale_version");
    let error = w.run(reject(proposal.id, 5)).await.unwrap_err();
    assert_eq!(error.status_code(), 409);
    let stored = get_proposal(w.db(), w.org, proposal.id).await.unwrap();
    assert_eq!(stored, proposal);
    w.drop().await;
}

#[tokio::test]
async fn attention_puts_overdue_first_and_acknowledge_clears_automatic_work() {
    let w = World::new().await;
    let (old, rejected) = (w.create("Old").await, w.create("Rejected").await);
    w.run(reject(rejected.id, 1)).await.unwrap();
    let bad = json!({ "input": { "kind": "company", "name": "" } });
    let failed = w
        .run(create("Failed", vec![step("clients.create", bad)]))
        .await;
    let failed = failed.unwrap();
    apply_proposal(w.db(), w.user, w.org, R::Owner, failed.id, 1)
        .await
        .unwrap();
    let newest = w.create("New").await;
    let tools = json!([{ "tool": "clients.create", "level": "notify" }]);
    let policy = json!({ "expected_version": 0, "deadline_days": 3, "tools": tools });
    let policy: UpdateAutonomy = serde_json::from_value(policy).unwrap();
    w.run(policy).await.unwrap();
    let notified = w.create("Notified").await.id;
    let notified = settle(w.db(), w.user, w.org, R::Owner, notified)
        .await
        .unwrap();
    let human = w.create("Human").await.id;
    let human = apply_proposal(w.db(), w.user, w.org, R::Admin, human, 1)
        .await
        .unwrap();
    let sql = "UPDATE ai_proposals SET due_at = now() - interval '1 minute' WHERE id = ANY($1)";
    let past = sqlx::query(sql).bind(vec![old.id, failed.id]);
    past.execute(w.db().pool()).await.unwrap();
    let attention = ["Old!", "Notified", "New", "Failed"];
    assert_eq!(w.listed(None, Some(true)).await, attention);
    let all = ["Human", "Notified", "New", "Failed", "Rejected", "Old!"];
    assert_eq!(w.listed(None, None).await, all);
    assert_eq!(w.listed(None, Some(false)).await, all);
    assert_eq!(w.listed(Some("pending"), Some(true)).await, ["Old!", "New"]);
    let ack = |id, expected_version| AcknowledgeProposal {
        id,
        expected_version,
    };
    assert_eq!(code(w.run(ack(notified.id, 1)).await), "stale_version");
    let nothing = "nothing_to_acknowledge";
    for (id, version) in [(newest.id, 1), (human.id, 2), (old.id, 1), (failed.id, 2)] {
        assert_eq!(code(w.run(ack(id, version)).await), nothing);
    }
    let missing = w.run(ack(Uuid::from_u128(5), 1)).await;
    assert_eq!(missing, Err(AppError::NotFound));
    let foreign = w.run_in(w.other, R::Owner, ack(notified.id, 2)).await;
    assert_eq!(foreign, Err(AppError::NotFound));
    let done = w.run_in(w.org, R::ReadOnly, ack(notified.id, 2)).await;
    let done = done.unwrap();
    assert_eq!((done.version, done.acknowledged_by), (3, Some(w.user)));
    assert!(done.acknowledged_at.is_some());
    assert_eq!([done.status, done.approval], ["applied", "auto_approved"]);
    assert_eq!(code(w.run(ack(notified.id, 3)).await), nothing);
    let rest = ["Old!", "New", "Failed"];
    assert_eq!(w.listed(None, Some(true)).await, rest);
    let audit = w.audit().await;
    let last = audit.iter().rfind(|row| row.1 == "ok").unwrap();
    let current = get_proposal(w.db(), w.org, notified.id).await.unwrap();
    let output = serde_json::to_value(&current).unwrap();
    assert_eq!(last.0, "ai.acknowledge_proposal");
    assert_eq!(last.3["output"], output);
    w.drop().await;
}
