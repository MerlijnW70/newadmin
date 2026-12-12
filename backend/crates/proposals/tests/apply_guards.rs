#![cfg(test)]

use apply_world::{World, chain, step};
use kernel::{ActorKind, AppError, MembershipRole as R, UserId};
use proposals::Approval;
use proposals::apply::locked_refusal;
use serde_json::json;

#[path = "support/apply_world.rs"]
pub mod apply_world;

#[tokio::test]
async fn e4_an_applied_proposal_is_not_open() {
    let w = World::new().await;
    let proposal = w.propose(chain("Consulting", "/id")).await;
    let applied = w.apply_as(R::Owner, &proposal).await.unwrap();
    let again = w.apply_as(R::Owner, &applied).await;
    assert_eq!(again.unwrap_err().code(), "proposal_not_open");
    let stale = w.apply_as(R::Owner, &proposal).await;
    assert_eq!(stale.unwrap_err().code(), "stale_version");
    assert_eq!(w.count("clients").await, 1);
    assert_eq!(w.audit().await.len(), 4);
    w.drop().await;
}

#[tokio::test]
async fn e4_two_concurrent_applies_produce_one_applied_result() {
    let w = World::new().await;
    let proposal = w.propose(chain("Consulting", "/id")).await;
    let (a, b) = tokio::join!(
        w.apply_as(R::Owner, &proposal),
        w.apply_as(R::Owner, &proposal)
    );
    let results = [a, b];
    let applied = results
        .iter()
        .filter(|r| r.as_ref().is_ok_and(|p| p.status == "applied"));
    assert_eq!(applied.count(), 1);
    let refused: Vec<&str> = results
        .iter()
        .filter_map(|r| r.as_ref().err())
        .map(|e| e.code().as_str())
        .collect();
    assert_eq!(refused.len(), 1);
    assert!(["proposal_not_open", "stale_version"].contains(&refused[0]));
    assert_eq!(w.count("clients").await, 1);
    assert_eq!(w.count("documents").await, 1);
    assert_eq!(w.count("document_lines").await, 1);
    w.drop().await;
}

#[tokio::test]
async fn an_approver_without_the_step_permission_fails_with_a_denied_row() {
    let w = World::new().await;
    let proposal = w.propose(chain("Consulting", "/id")).await;
    let failed = w.apply_as(R::ReadOnly, &proposal).await.unwrap();
    assert_eq!(failed.failed_step, Some(0));
    assert_eq!(failed.error_code.as_deref(), Some("permission_denied"));
    assert_eq!(
        failed.error_message.as_deref(),
        Some("denied: permission_denied")
    );
    let audit = w.audit().await;
    assert_eq!(
        (audit[0].2.as_str(), audit[0].3.as_str()),
        ("clients.create", "denied")
    );
    assert_eq!(audit[0].4, None);
    assert_eq!(audit[1].3, "error");
    assert_eq!(w.count("clients").await, 0);
    w.drop().await;
}

#[test]
fn refusals_after_the_lock_follow_version_then_status() {
    assert_eq!(locked_refusal(None, 1), Some(AppError::NotFound));
    assert_eq!(locked_refusal(Some((1, "pending".into())), 1), None);
    let stale = locked_refusal(Some((2, "pending".into())), 1).unwrap();
    assert_eq!(stale.code(), "stale_version");
    for status in ["failed", "applied", "rejected"] {
        let closed = locked_refusal(Some((1, status.into())), 1).unwrap();
        assert_eq!(closed.code(), "proposal_not_open", "{status}");
    }
}

#[tokio::test]
async fn e5_a_failed_auto_apply_stays_pending_review_and_e3_issue_is_never_automatic() {
    let w = World::new().await;
    w.set_policy(&[
        ("clients.create", "autonomous", None),
        ("documents.create", "notify", None),
    ])
    .await;
    let bad = step(
        "clients.create",
        json!({ "input": { "kind": "company", "name": "" } }),
    );
    let failed = w.settled(vec![chain("x", "/id").remove(0), bad]).await;
    assert_eq!(
        (failed.status.as_str(), failed.approval.as_str()),
        ("failed", "pending_review")
    );
    assert_eq!((failed.failed_step, failed.policy_version), (Some(1), None));
    assert_eq!((failed.decided_at, failed.acknowledged_at), (None, None));
    assert_eq!(w.count("clients").await, 0);
    let audit = w.audit().await;
    let last = &audit[audit.len() - 1];
    assert_eq!(
        (last.1.as_str(), last.2.as_str(), last.3.as_str()),
        ("ai", "ai.apply_proposal", "error")
    );
    assert_eq!(last.5["approval"], "auto_approved");
    let issue = step(
        "documents.issue",
        json!({ "id": failed.id, "expected_version": 1 }),
    );
    let held = w.settled(vec![chain("x", "/id").remove(0), issue]).await;
    assert_eq!(
        (held.status.as_str(), held.approval.as_str()),
        ("pending", "pending_review")
    );
    let mut steps = chain("x", "/id");
    steps.truncate(2);
    let notified = w.settled(steps).await;
    assert_eq!(
        (notified.status.as_str(), notified.approval.as_str()),
        ("applied", "auto_approved")
    );
    assert_eq!(
        (notified.acknowledged_at, notified.acknowledged_by),
        (None, None)
    );
    assert_eq!(w.count("clients").await, 1);
    w.drop().await;
}

#[test]
fn approvals_name_their_actor_audit_input_and_decision() {
    let user = UserId::from_uuid(sqlx::types::Uuid::from_u128(7));
    let auto = Approval::Auto {
        policy_version: 3,
        acknowledge: false,
    };
    assert_eq!(Approval::Human.actor(user).kind, ActorKind::Human);
    assert_eq!(auto.actor(user).kind, ActorKind::Ai);
    let id = sqlx::types::Uuid::from_u128(9);
    let human = json!({ "id": id, "expected_version": 2, "steps": 4 });
    assert_eq!(Approval::Human.audit_input(id, 2, 4), human);
    let input = json!({ "id": id, "expected_version": 2, "steps": 4, "approval": "auto_approved", "policy_version": 3 });
    assert_eq!(auto.audit_input(id, 2, 4), input);
    let decided = ("human_approved", Some(user.as_uuid()), None, true);
    assert_eq!(Approval::Human.decided(user), decided);
    assert_eq!(auto.decided(user), ("auto_approved", None, Some(3), false));
}
