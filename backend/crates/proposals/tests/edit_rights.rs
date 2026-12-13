#![cfg(test)]

use kernel::{AppError, AppResult, MembershipRole as R, UserId};
use proposals::edit_rights::{PROPOSAL_NOT_YOURS, may_change, proposal_not_yours};
use proposals::{AcknowledgeProposal, Proposal, RejectProposal, UpdateProposal, settle};
use serde_json::json;
use sqlx::types::Uuid;
use support::{World, payment, step};

pub mod support;

fn update(proposal: &Proposal, summary: &str) -> UpdateProposal {
    UpdateProposal {
        id: proposal.id,
        expected_version: proposal.version,
        summary: summary.into(),
        steps: proposal
            .steps
            .iter()
            .map(|s| step(&s.tool, s.input.clone()))
            .collect(),
    }
}

fn reject(proposal: &Proposal) -> RejectProposal {
    RejectProposal {
        id: proposal.id,
        expected_version: proposal.version,
    }
}

fn denied(result: AppResult<Proposal>) {
    assert_eq!(result.unwrap_err(), proposal_not_yours());
}

fn client() -> Vec<proposals::ProposalStepInput> {
    vec![step(
        "clients.create",
        json!({ "input": { "kind": "company", "name": "Fictional Mill BV" } }),
    )]
}

#[tokio::test]
async fn e6_a_member_changes_its_own_proposal() {
    let w = World::new().await;
    let own = w.propose(w.member, R::Member, client()).await;
    let edited = w.run(w.member, R::Member, update(&own, "Mine")).await;
    let edited = edited.unwrap();
    assert_eq!((edited.summary.as_str(), edited.version), ("Mine", 2));
    let rejected = w.run(w.member, R::Member, reject(&edited)).await.unwrap();
    assert_eq!(rejected.status, "rejected");
    w.drop().await;
}

#[tokio::test]
async fn e6_only_roles_that_allow_every_step_change_an_owner_proposal() {
    let w = World::new().await;
    let invoice = w.invoice().await;
    let owned = w
        .propose(w.owner, R::Owner, vec![payment(&invoice, "10.00")])
        .await;
    for (user, role) in [(w.reader, R::ReadOnly), (w.member, R::Member)] {
        denied(w.run(user, role, update(&owned, "Taken")).await);
        denied(w.run(user, role, reject(&owned)).await);
    }
    let stored = proposals::get_proposal(w.db(), w.org, owned.id).await;
    assert_eq!(stored.unwrap(), owned);
    let by_admin = w.run(w.admin, R::Admin, update(&owned, "Checked")).await;
    let by_admin = by_admin.unwrap();
    assert_eq!(by_admin.version, 2);
    let by_owner = w.run(w.owner, R::Owner, update(&by_admin, "Again")).await;
    let by_owner = by_owner.unwrap();
    denied(w.run(w.reader, R::ReadOnly, reject(&by_owner)).await);
    let rejected = w.run(w.admin, R::Admin, reject(&by_owner)).await.unwrap();
    assert_eq!(rejected.status, "rejected");
    let second = w
        .propose(w.owner, R::Owner, vec![payment(&invoice, "10.00")])
        .await;
    let rejected = w.run(w.owner, R::Owner, reject(&second)).await.unwrap();
    assert_eq!(rejected.decided_by, Some(w.owner));
    let missing = RejectProposal {
        id: Uuid::new_v4(),
        expected_version: 1,
    };
    let missing = w.run(w.reader, R::ReadOnly, missing).await;
    assert_eq!(missing.unwrap_err(), AppError::NotFound);
    w.drop().await;
}

#[tokio::test]
async fn r6_acknowledge_follows_the_same_rights() {
    let w = World::new().await;
    w.set_policy(&[("clients.create", "notify", None, None)])
        .await;
    let created = w.propose(w.owner, R::Owner, client()).await;
    let applied = settle(w.db(), w.owner, w.org, R::Owner, created.id).await;
    let applied = applied.unwrap();
    assert_eq!(applied.acknowledged_at, None);
    let ack = AcknowledgeProposal {
        id: applied.id,
        expected_version: applied.version,
    };
    denied(w.run(w.reader, R::ReadOnly, ack.clone()).await);
    let done = w.run(w.member, R::Member, ack).await.unwrap();
    assert_eq!(done.acknowledged_by, Some(w.member));
    w.drop().await;
}

#[test]
fn r6_rights_need_the_creator_or_every_tool() {
    let owner = UserId::from_uuid(Uuid::new_v4());
    let other = UserId::from_uuid(Uuid::new_v4());
    let tools = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let mixed = tools(&["clients.create", "payments.record"]);
    assert!(may_change(owner, owner, R::ReadOnly, &mixed));
    assert!(may_change(owner, other, R::Admin, &mixed));
    assert!(!may_change(owner, other, R::Member, &mixed));
    assert!(!may_change(owner, other, R::Bookkeeper, &mixed));
    assert!(may_change(
        owner,
        other,
        R::Member,
        &tools(&["clients.create"])
    ));
    assert!(!may_change(
        owner,
        other,
        R::Owner,
        &tools(&["members.invite"])
    ));
    assert_eq!(PROPOSAL_NOT_YOURS.as_str(), "proposal_not_yours");
    let AppError::Denied { code } = proposal_not_yours() else {
        unreachable!()
    };
    assert_eq!(code, PROPOSAL_NOT_YOURS);
}
