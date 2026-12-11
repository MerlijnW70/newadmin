#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppError, AppResult, FieldError, MembershipRole as R};
use kernel::{TenantId, UserId};
use proposals::{
    AcknowledgeProposal, CreateProposal, Proposal, ProposalStepInput, RejectProposal,
    UpdateAutonomy, UpdateProposal, apply_proposal, get_proposal, list_proposals, settle,
};
use serde_json::{Value, json};
use sqlx::types::Uuid;

struct World {
    test_db: TestDb,
    org: TenantId,
    other: TenantId,
    user: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let mut orgs = Vec::new();
        for slug in ["alpha", "beta"] {
            let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
            let id = sqlx::query_scalar(sql).bind(slug).fetch_one(pool).await;
            orgs.push(TenantId::from_uuid(id.unwrap()));
        }
        let sql = "INSERT INTO users (email, display_name) VALUES ('ann@x.test', 'A') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        World {
            org: orgs[0],
            other: orgs[1],
            user: UserId::from_uuid(user),
            test_db,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn run_in<C: Command>(&self, org: TenantId, role: R, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, org, role, cmd).await
    }

    async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        self.run_in(self.org, R::Owner, cmd).await
    }

    async fn create(&self, summary: &str) -> Proposal {
        self.run(create(summary, vec![client_step("Fictional Bakery")]))
            .await
            .unwrap()
    }

    async fn audit(&self) -> Vec<(String, String, Option<String>, Value)> {
        let sql = "SELECT command, outcome, error_code, input::text FROM audit_log ORDER BY id";
        let rows: Vec<(String, String, Option<String>, String)> = sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap();
        rows.into_iter()
            .map(|(c, o, e, i)| (c, o, e, serde_json::from_str(&i).unwrap()))
            .collect()
    }

    async fn listed(&self, status: Option<&str>, attention: Option<bool>) -> Vec<String> {
        let found = list_proposals(
            self.db(),
            self.org,
            status.map(String::from),
            attention,
            None,
        );
        let found = found.await.unwrap().into_iter();
        found
            .map(|p| p.summary + if p.overdue { "!" } else { "" })
            .collect()
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn step(tool: &str, input: Value) -> ProposalStepInput {
    ProposalStepInput {
        tool: tool.into(),
        input,
    }
}

fn client_step(name: &str) -> ProposalStepInput {
    step(
        "clients.create",
        json!({ "input": { "kind": "company", "name": name } }),
    )
}

fn create(summary: &str, steps: Vec<ProposalStepInput>) -> CreateProposal {
    CreateProposal {
        summary: summary.into(),
        steps,
        ..Default::default()
    }
}

fn update(p: &Proposal, summary: &str, steps: Vec<ProposalStepInput>) -> UpdateProposal {
    UpdateProposal {
        id: p.id,
        expected_version: p.version,
        summary: summary.into(),
        steps,
    }
}

fn reject(id: Uuid, expected_version: i32) -> RejectProposal {
    RejectProposal {
        id,
        expected_version,
    }
}

fn fields(result: AppResult<Proposal>) -> Vec<(String, &'static str)> {
    let fields = match result {
        Err(AppError::Validation { fields }) => fields,
        _ => Vec::new(),
    };
    fields
        .into_iter()
        .map(|FieldError { field, code, .. }| (field, code))
        .collect()
}

fn denied() -> AppError {
    AppError::Denied {
        code: "permission_denied",
    }
}

fn code(result: AppResult<Proposal>) -> &'static str {
    result.unwrap_err().code()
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
    use proposals::query::clamp_limit;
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
        assert_eq!(clamp_limit(limit), clamped, "{limit:?}");
    }
    assert_eq!(effect_of("clients.create"), Some(tools::Effect::Write));
    assert_eq!(effect_of("clients.get"), Some(tools::Effect::Read));
    assert_eq!(effect_of("members.invite"), None);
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
