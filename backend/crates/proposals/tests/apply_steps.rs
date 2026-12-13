#![cfg(test)]

use apply_world::{World, chain, step};
use kernel::{AppError, Code, MembershipRole as R};
use proposals::apply::error_message;
use proposals::{Proposal, ProposalStepInput};
use serde_json::{Value, json};

#[path = "support/apply_world.rs"]
pub mod apply_world;

const X: Code = Code::new("x");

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
    assert_eq!(failed.error_message.as_deref(), Some("Validation failed"));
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

#[test]
fn error_messages_are_cut_to_five_hundred_characters() {
    let long = AppError::BadRequest {
        code: X,
        message: "é".repeat(600),
    };
    let message = error_message(&long);
    assert_eq!(message.chars().count(), 500);
    assert!(message.starts_with("é"));
    let short = AppError::BadRequest {
        code: X,
        message: "x".repeat(500),
    };
    assert_eq!(error_message(&short).chars().count(), 500);
    assert_eq!(error_message(&AppError::NotFound), "Resource not found");
    let internal = AppError::Internal("secret".into());
    assert_eq!(error_message(&internal), "Internal server error");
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
