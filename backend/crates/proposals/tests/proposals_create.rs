#![cfg(test)]

use commands::batch::PERMISSION_DENIED;
use kernel::{AppError, AppResult, FieldError, MembershipRole as R};
use proposal_world::{World, client_step, create, reject, step, update};
use proposals::{Proposal, apply_proposal, get_proposal, list_proposals};
use serde_json::json;
use sqlx::types::Uuid;

#[path = "support/proposal_world.rs"]
pub mod proposal_world;

fn fields(result: AppResult<Proposal>) -> Vec<(String, &'static str)> {
    let fields = match result {
        Err(AppError::Validation { fields }) => fields,
        _ => Vec::new(),
    };
    fields
        .into_iter()
        .map(|FieldError { field, code, .. }| (field, code.as_str()))
        .collect()
}

fn denied() -> AppError {
    AppError::Denied {
        code: PERMISSION_DENIED,
    }
}

#[tokio::test]
async fn create_get_and_list_with_the_status_filter() {
    let w = World::new().await;
    let first = w.create("  Add a bakery  ").await;
    assert_eq!(first.summary, "Add a bakery");
    assert_eq!(first.status, "pending");
    assert_eq!(first.version, 1);
    assert_eq!(first.created_by, w.user);
    assert_eq!((first.decided_by, first.decided_at.clone()), (None, None));
    assert_eq!(first.failed_step, None);
    assert_eq!(
        (first.error_code.clone(), first.error_message.clone()),
        (None, None)
    );
    let step = &first.steps[0];
    assert_eq!((step.position, step.tool.as_str()), (0, "clients.create"));
    assert_eq!(serde_json::to_value(step.effect).unwrap(), json!("write"));
    assert_eq!(step.input["input"]["name"], "Fictional Bakery");
    assert_eq!(step.output, None);
    assert!(first.created_at.ends_with('Z'));
    let second = w
        .run(create("Two", vec![client_step("A"), client_step("B")]))
        .await
        .unwrap();
    let positions: Vec<i32> = second.steps.iter().map(|s| s.position).collect();
    assert_eq!(positions, [0, 1]);
    assert_eq!(get_proposal(w.db(), w.org, first.id).await.unwrap(), first);
    let rejected = w.run(reject(second.id, 1)).await.unwrap();
    let all = list_proposals(w.db(), w.org, None, None, None)
        .await
        .unwrap();
    assert_eq!(all, [rejected.clone(), first.clone()]);
    let pending = list_proposals(w.db(), w.org, Some("pending".into()), None, None).await;
    assert_eq!(pending.unwrap(), vec![first.clone()]);
    let only = list_proposals(w.db(), w.org, Some("rejected".into()), None, Some(0)).await;
    assert_eq!(only.unwrap(), [rejected]);
    let one = list_proposals(w.db(), w.org, None, None, Some(1))
        .await
        .unwrap();
    assert_eq!(one.len(), 1);
    let none = list_proposals(w.db(), w.org, Some("applied".into()), None, None).await;
    assert_eq!(none.unwrap(), []);
    let bad = list_proposals(w.db(), w.org, Some("open".into()), None, None).await;
    assert_eq!(bad.unwrap_err().code(), "invalid_status");
    let audit = w.audit().await;
    assert_eq!(audit[0].0, "ai.create_proposal");
    assert_eq!(audit[0].1, "ok");
    let output = serde_json::to_value(&first).unwrap();
    assert_eq!(audit[0].3["output"], output);
    assert_eq!(audit[0].3["input"]["summary"], "  Add a bakery  ");
    w.drop().await;
}

#[tokio::test]
async fn every_validation_code_is_reported_together() {
    let w = World::new().await;
    let result = w.run(create(" ", vec![])).await;
    let expected = vec![
        ("summary".to_string(), "invalid_length"),
        ("steps".to_string(), "invalid_count"),
    ];
    assert_eq!(fields(result), expected);
    let long = "x".repeat(501);
    assert_eq!(
        fields(w.run(create(&long, vec![client_step("A")])).await)[0].1,
        "invalid_length"
    );
    let fits = w
        .run(create(&"é".repeat(500), vec![client_step("A")]))
        .await;
    assert_eq!(fits.unwrap().summary.chars().count(), 500);
    let many = vec![client_step("A"); 51];
    assert_eq!(
        fields(w.run(create("S", many)).await),
        [("steps".into(), "invalid_count")]
    );
    let fifty = w.run(create("S", vec![client_step("A"); 50])).await;
    assert_eq!(fifty.unwrap().steps.len(), 50);
    let bad_ref =
        json!({ "kind": "invoice", "header": { "client_id": { "$step": 2, "$pointer": "/id" } } });
    let steps = vec![
        step("members.invite", json!({})),
        step(
            "clients.get",
            json!({ "id": { "$step": 0, "$pointer": "/id" } }),
        ),
        step("documents.create", bad_ref),
    ];
    let expected = vec![
        ("steps[0].tool".to_string(), "unknown_tool"),
        ("steps[1].tool".to_string(), "write_tool_required"),
        ("steps[2].input".to_string(), "invalid_step_reference"),
    ];
    assert_eq!(fields(w.run(create("S", steps)).await), expected);
    let proposals = list_proposals(w.db(), w.org, None, None, None)
        .await
        .unwrap();
    assert_eq!(proposals.len(), 2);
    w.drop().await;
}

#[tokio::test]
async fn the_role_must_allow_every_step() {
    let w = World::new().await;
    let read_only = w
        .run_in(w.org, R::ReadOnly, create("S", vec![client_step("A")]))
        .await;
    assert_eq!(read_only, Err(denied()));
    let issue = step(
        "documents.issue",
        json!({ "id": Uuid::from_u128(1), "expected_version": 1 }),
    );
    let booked = w
        .run_in(w.org, R::Bookkeeper, create("Issue", vec![issue.clone()]))
        .await;
    assert_eq!(booked.unwrap().steps[0].tool, "documents.issue");
    let mixed = create("Mixed", vec![issue, client_step("A")]);
    assert_eq!(w.run_in(w.org, R::Bookkeeper, mixed).await, Err(denied()));
    let first = w.create("Mine").await;
    let changed = update(&first, "Changed", vec![client_step("B")]);
    assert_eq!(w.run_in(w.org, R::Bookkeeper, changed).await, Err(denied()));
    let rows = w.audit().await;
    assert_eq!(rows[0].1, "error");
    assert_eq!(rows[0].2.as_deref(), Some("permission_denied"));
    assert_eq!(
        list_proposals(w.db(), w.org, None, None, None)
            .await
            .unwrap()
            .len(),
        2
    );
    w.drop().await;
}

#[tokio::test]
async fn proposals_are_isolated_per_tenant() {
    let w = World::new().await;
    let proposal = w.create("Mine").await;
    let other = get_proposal(w.db(), w.other, proposal.id).await;
    assert_eq!(other, Err(AppError::NotFound));
    let listed = list_proposals(w.db(), w.other, None, None, None)
        .await
        .unwrap();
    assert_eq!(listed, []);
    let changed = update(&proposal, "Theirs", vec![client_step("B")]);
    assert_eq!(
        w.run_in(w.other, R::Owner, changed).await,
        Err(AppError::NotFound)
    );
    let rejected = w.run_in(w.other, R::Owner, reject(proposal.id, 1)).await;
    assert_eq!(rejected, Err(AppError::NotFound));
    let applied = apply_proposal(w.db(), w.user, w.other, R::Owner, proposal.id, 1).await;
    assert_eq!(applied, Err(AppError::NotFound));
    let missing = get_proposal(w.db(), w.org, Uuid::from_u128(9)).await;
    assert_eq!(missing, Err(AppError::NotFound));
    assert_eq!(
        get_proposal(w.db(), w.org, proposal.id).await.unwrap(),
        proposal
    );
    w.drop().await;
}

#[test]
fn limits_are_clamped_and_effects_come_from_the_registry() {
    use proposals::model::effect_of;
    use proposals::query::PAGE_SIZE;
    let cases = [
        (None, 50),
        (Some(i64::MIN), 1),
        (Some(0), 1),
        (Some(1), 1),
        (Some(2), 2),
        (Some(99), 99),
        (Some(100), 100),
        (Some(101), 100),
        (Some(i64::MAX), 100),
    ];
    for (limit, clamped) in cases {
        assert_eq!(PAGE_SIZE.limit(limit).get(), clamped, "{limit:?}");
    }
    assert_eq!(effect_of("clients.create"), Some(tools::Effect::Write));
    assert_eq!(effect_of("clients.get"), Some(tools::Effect::Read));
    assert_eq!(effect_of("members.invite"), None);
}
