#![cfg(test)]

use commands::execute;
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId, UserId};
use proposals::apply::{error_message, locked_refusal};
use proposals::{
    Approval, CreateProposal, Proposal, ProposalStepInput, ToolAutonomyInput, UpdateAutonomy,
    apply_proposal, settle,
};
use serde_json::{Value, json};

type Audit<U, I> = (Option<U>, String, String, String, Option<String>, I);
type AuditRow = Audit<UserId, Value>;

struct World {
    test_db: TestDb,
    org: TenantId,
    author: UserId,
    approver: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let sql = "INSERT INTO organizations (name, slug) VALUES ('Alpha', 'alpha') RETURNING id";
        let org = TenantId::from_uuid(sqlx::query_scalar(sql).fetch_one(pool).await.unwrap());
        let mut users = Vec::new();
        for email in ["ann@x.test", "bob@x.test"] {
            let sql = "INSERT INTO users (email, display_name) VALUES ($1, 'U') RETURNING id";
            let id = sqlx::query_scalar(sql).bind(email).fetch_one(pool).await;
            users.push(UserId::from_uuid(id.unwrap()));
        }
        World {
            test_db,
            org,
            author: users[0],
            approver: users[1],
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn propose(&self, steps: Vec<ProposalStepInput>) -> Proposal {
        let actor = Actor {
            user_id: self.author,
            kind: ActorKind::Human,
        };
        let cmd = CreateProposal {
            summary: "Draft an invoice".into(),
            steps,
            ..Default::default()
        };
        execute(self.db(), actor, self.org, R::Owner, cmd)
            .await
            .unwrap()
    }

    async fn set_policy(&self, tools: &[(&str, &str, Option<&str>)]) {
        let actor = Actor {
            user_id: self.author,
            kind: ActorKind::Human,
        };
        let tools = tools.iter().map(|(tool, level, max)| ToolAutonomyInput {
            tool: tool.to_string(),
            level: level.to_string(),
            max_amount: max.map(String::from),
        });
        let cmd = UpdateAutonomy {
            expected_version: 0,
            deadline_days: 3,
            tools: tools.collect(),
        };
        execute(self.db(), actor, self.org, R::Owner, cmd)
            .await
            .unwrap();
    }

    async fn settled(&self, steps: Vec<ProposalStepInput>) -> Proposal {
        let p = self.propose(steps).await;
        settle(self.db(), self.author, self.org, R::Owner, p.id)
            .await
            .unwrap()
    }

    async fn apply_as(&self, role: R, p: &Proposal) -> AppResult<Proposal> {
        apply_proposal(self.db(), self.approver, self.org, role, p.id, p.version).await
    }

    async fn count(&self, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        sqlx::query_scalar(&sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    async fn audit(&self) -> Vec<AuditRow> {
        let sql = "SELECT actor_user_id, actor_kind, command, outcome, error_code, input::text \
                   FROM audit_log WHERE command <> 'ai.create_proposal' ORDER BY id";
        let rows: Vec<Audit<sqlx::types::Uuid, String>> = sqlx::query_as(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap();
        rows.into_iter()
            .map(|(u, k, c, o, e, i)| {
                (
                    u.map(UserId::from_uuid),
                    k,
                    c,
                    o,
                    e,
                    serde_json::from_str(&i).unwrap(),
                )
            })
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

fn reference(step: u64, pointer: &str) -> Value {
    json!({ "$step": step, "$pointer": pointer })
}

fn line(description: &str) -> Value {
    json!({
        "description": description,
        "quantity": "2",
        "unit": "hour",
        "unit_price": "50.00",
        "vat": { "category": "S", "basis_points": 2100 },
    })
}

fn chain(description: &str, client_pointer: &str) -> Vec<ProposalStepInput> {
    let client = json!({ "input": { "kind": "company", "name": "Fictional Bakery BV" } });
    let header = json!({ "client_id": reference(0, client_pointer) });
    let add = json!({
        "id": reference(1, "/id"),
        "expected_version": reference(1, "/version"),
        "line": line(description),
    });
    vec![
        step("clients.create", client),
        step(
            "documents.create",
            json!({ "kind": "invoice", "header": header }),
        ),
        step("documents.add_line", add),
    ]
}

fn apply_input(p: &Proposal) -> Value {
    json!({ "id": p.id, "expected_version": p.version, "steps": p.steps.len() })
}

#[tokio::test]
async fn e1_a_chained_draft_invoice_is_applied_by_the_ai_for_the_approver() {
    let w = World::new().await;
    let proposal = w.propose(chain("Consulting", "/id")).await;
    let applied = w.apply_as(R::Member, &proposal).await.unwrap();
    assert_eq!(applied.status, "applied");
    assert_eq!(applied.version, 2);
    assert_eq!(applied.decided_by, Some(w.approver));
    assert_eq!(
        (applied.approval.as_str(), applied.policy_version),
        ("human_approved", None)
    );
    assert_eq!(applied.acknowledged_by, Some(w.approver));
    assert_eq!(applied.acknowledged_at, applied.decided_at);
    assert!(applied.decided_at.is_some());
    assert_eq!(applied.failed_step, None);
    assert_eq!(w.count("clients").await, 1);
    assert_eq!(w.count("documents").await, 1);
    assert_eq!(w.count("document_lines").await, 1);
    let outputs: Vec<&Value> = applied
        .steps
        .iter()
        .map(|s| s.output.as_ref().unwrap())
        .collect();
    assert_eq!(outputs[0]["name"], "Fictional Bakery BV");
    assert_eq!(outputs[1]["client_id"], outputs[0]["id"]);
    assert_eq!(outputs[2]["id"], outputs[1]["id"]);
    assert_eq!(outputs[2]["lines"][0]["description"], "Consulting");
    assert_eq!(outputs[2]["version"], 2);
    assert_eq!(applied.steps[2].input, proposal.steps[2].input);
    let audit = w.audit().await;
    let ai = Some(w.approver);
    let commands: Vec<_> = audit
        .iter()
        .map(|r| (r.0, r.1.as_str(), r.2.as_str(), r.3.as_str()))
        .collect();
    assert_eq!(
        commands,
        [
            (ai, "ai", "clients.create", "ok"),
            (ai, "ai", "documents.create", "ok"),
            (ai, "ai", "documents.add_line", "ok"),
            (ai, "human", "ai.apply_proposal", "ok"),
        ]
    );
    assert_eq!(audit[2].5["input"]["expected_version"], 1);
    assert_eq!(audit[3].4, None);
    assert_eq!(audit[3].5, apply_input(&proposal));
    w.drop().await;
}

#[tokio::test]
async fn e2_a_failing_step_rolls_back_every_change() {
    let w = World::new().await;
    let proposal = w.propose(chain("", "/id")).await;
    let failed = w.apply_as(R::Owner, &proposal).await.unwrap();
    assert_eq!(failed.status, "failed");
    assert_eq!(failed.version, 2);
    assert_eq!(failed.failed_step, Some(2));
    assert_eq!(failed.error_code.as_deref(), Some("validation_failed"));
    assert_eq!(failed.error_message.as_deref(), Some("validation failed"));
    assert_eq!((failed.decided_by, failed.decided_at.clone()), (None, None));
    assert_eq!(failed.approval, "pending_review");
    assert_eq!(
        (failed.acknowledged_at, failed.acknowledged_by),
        (None, None)
    );
    assert!(failed.steps.iter().all(|s| s.output.is_none()));
    assert_eq!(w.count("clients").await, 0);
    assert_eq!(w.count("documents").await, 0);
    let audit = w.audit().await;
    assert_eq!(audit.len(), 2);
    let (user, kind, command, outcome, code, input) = &audit[0];
    assert_eq!(
        (user, kind.as_str(), command.as_str()),
        (&Some(w.approver), "ai", "documents.add_line")
    );
    assert_eq!(
        (outcome.as_str(), code.as_deref()),
        ("error", Some("validation_failed"))
    );
    assert_eq!(input["line"]["description"], "");
    assert!(input["id"].is_string());
    assert_eq!(input["expected_version"], 1);
    let (user, kind, command, outcome, code, input) = &audit[1];
    assert_eq!(
        (user, kind.as_str(), command.as_str()),
        (&Some(w.approver), "human", "ai.apply_proposal")
    );
    assert_eq!(
        (outcome.as_str(), code.as_deref()),
        ("error", Some("validation_failed"))
    );
    assert_eq!(input, &apply_input(&proposal));
    w.drop().await;
}

#[tokio::test]
async fn e3_a_reference_that_does_not_resolve_fails_at_its_step() {
    let w = World::new().await;
    let proposal = w.propose(chain("Consulting", "/nope")).await;
    let failed = w.apply_as(R::Owner, &proposal).await.unwrap();
    assert_eq!(failed.status, "failed");
    assert_eq!(failed.failed_step, Some(1));
    assert_eq!(failed.error_code.as_deref(), Some("invalid_step_reference"));
    assert!(failed.error_message.as_deref().unwrap().contains("/nope"));
    assert_eq!(w.count("clients").await, 0);
    assert_eq!(w.count("documents").await, 0);
    let audit = w.audit().await;
    assert_eq!(audit.len(), 2);
    assert_eq!(audit[0].2, "documents.create");
    assert_eq!(audit[0].3, "error");
    assert_eq!(audit[0].4.as_deref(), Some("invalid_step_reference"));
    assert_eq!(audit[0].5, proposal.steps[1].input);
    assert_eq!(audit[1].2, "ai.apply_proposal");
    assert_eq!(audit[1].4.as_deref(), Some("invalid_step_reference"));
    w.drop().await;
}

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
        .map(|e| e.code())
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

#[test]
fn error_messages_are_cut_to_five_hundred_characters() {
    let long = AppError::Internal("é".repeat(600));
    let message = error_message(&long);
    assert_eq!(message.chars().count(), 500);
    assert!(message.starts_with("internal error: é"));
    let short = AppError::Internal("x".repeat(484));
    assert_eq!(error_message(&short).chars().count(), 500);
    assert_eq!(error_message(&AppError::NotFound), "not found");
}

fn payment(document: Value, amount: &str) -> Vec<ProposalStepInput> {
    let input = json!({ "document_id": document, "amount": amount, "paid_on": "2024-05-01", "method": "cash" });
    vec![step("payments.record", input)]
}

#[tokio::test]
async fn e4_payments_settle_by_their_amount_limit() {
    let w = World::new().await;
    let sql = "WITH c AS (INSERT INTO clients (organization_id, kind, name) \
               VALUES ($1, 'company', 'Fictional Buyer BV') RETURNING id, organization_id) \
               INSERT INTO documents (organization_id, kind, status, client_id, locale, number, \
               issue_date, seller, buyer) SELECT organization_id, 'invoice', 'issued', id, 'nl', \
               'F-0001', DATE '2024-04-01', '{}'::jsonb, '{}'::jsonb FROM c RETURNING id::text";
    let query = sqlx::query_scalar(sql).bind(w.org.as_uuid());
    let invoice: String = query.fetch_one(w.db().pool()).await.unwrap();
    w.set_policy(&[("payments.record", "autonomous", Some("500.00"))])
        .await;
    let applied = w.settled(payment(json!(invoice), "500.00")).await;
    assert_eq!(
        (applied.status.as_str(), applied.approval.as_str()),
        ("applied", "auto_approved")
    );
    assert_eq!((applied.policy_version, applied.version), (Some(1), 2));
    assert_eq!((applied.decided_by, applied.acknowledged_by), (None, None));
    assert!(applied.decided_at.is_some());
    assert_eq!(applied.acknowledged_at, applied.decided_at);
    assert_eq!(
        applied.steps[0].output.as_ref().unwrap()["amount"],
        "500.00"
    );
    for amount in ["500.01", "-600.00"] {
        let held = w.settled(payment(json!(invoice), amount)).await;
        assert_eq!(
            (held.status.as_str(), held.approval.as_str(), held.version),
            ("pending", "pending_review", 1)
        );
        assert_eq!((held.decided_at, held.policy_version), (None, None));
    }
    assert_eq!(w.count("payments").await, 1);
    let audit = w.audit().await;
    let rows: Vec<_> = audit
        .iter()
        .map(|r| (r.0, r.1.as_str(), r.2.as_str()))
        .collect();
    let ai = Some(w.author);
    assert_eq!(
        rows,
        [
            (ai, "human", "ai.update_autonomy"),
            (ai, "ai", "payments.record"),
            (ai, "ai", "ai.apply_proposal"),
        ]
    );
    let input = json!({ "id": applied.id, "expected_version": 1, "steps": 1, "approval": "auto_approved", "policy_version": 1 });
    assert_eq!(audit[2].5, input);
    w.drop().await;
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
