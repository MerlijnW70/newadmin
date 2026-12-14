#![cfg(test)]

mod support;

use ai::{Mode, ToolDef};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use commands::execute;
use extraction::prompt::{SYSTEM, TOOL_DESCRIPTION, USER_TEXT, file_block};
use extraction::run::{
    ALL_PASSED, EXTRACT_COMMAND, EXTRACTION_OPEN, FAILED, PROPOSED, UNAVAILABLE,
};
use inbox::record::{EXTRACTION_ORIGIN, NOT_PENDING};
use inbox::{DocumentFields, RecordInboxFields};
use kernel::{AppError, MembershipRole};
use proposals::model::Origin;
use proposals::{Proposal, RejectProposal, apply_proposal};
use serde_json::{Value, json};
use support::{
    JPEG, LARGE, ORG_COC, ORG_EMAIL, ORG_NAME, PDF, PNG, SMALL, Scripted, World, call_with, fields,
    no_call, usage, with,
};
use tools::input_schema;
use uuid::Uuid;

fn conflict_code(result: Result<Proposal, AppError>) -> kernel::Code {
    match result {
        Err(error @ AppError::Conflict { .. }) => error.code(),
        other => panic!("expected a conflict, got {other:?}"),
    }
}

fn step_input(inbox_id: Uuid, input: Value) -> Value {
    json!({ "inbox_id": inbox_id, "fields": input })
}

#[test]
fn r5_codes_and_texts_are_fixed() {
    assert_eq!(EXTRACT_COMMAND, "inbox.extract");
    assert_eq!(EXTRACTION_OPEN, "inbox_extraction_open");
    assert_eq!(UNAVAILABLE, "ai_extraction_unavailable");
    assert_eq!(FAILED, "inbox_extraction_failed");
    assert_eq!((ALL_PASSED, PROPOSED), ("All checks passed", "proposed"));
    assert_eq!(EXTRACTION_ORIGIN, Origin::Extraction.as_str());
}

#[tokio::test]
async fn r5_a_clean_small_result_gives_one_call_and_a_proposal() {
    let world = World::new().await;
    let inbox_id = world.upload("scan.pdf", PDF).await;
    let provider = Scripted::new(vec![call_with(fields(), 1)]);
    let proposal = world.extract(&provider, inbox_id).await.unwrap();
    assert_eq!(provider.models(), [SMALL]);
    let usage_rows = world.usage_rows().await;
    assert_eq!(usage_rows.len(), 1);
    assert_eq!(proposal.origin, "extraction");
    assert_eq!(proposal.model.as_deref(), Some(SMALL));
    assert_eq!(proposal.usage_id, Some(usage_rows[0].0));
    assert_eq!(
        proposal.summary,
        "Fields for SUP-2026-0301 from Fictional Paper BV"
    );
    assert_eq!(proposal.rationale.as_deref(), Some(ALL_PASSED));
    assert_eq!(
        (proposal.status.as_str(), proposal.approval.as_str()),
        ("pending", "pending_review")
    );
    assert_eq!(proposal.created_by, world.user);
    assert_eq!(proposal.steps.len(), 1);
    assert_eq!(proposal.steps[0].tool, "inbox.record_fields");
    assert_eq!(proposal.steps[0].input, step_input(inbox_id, fields()));
    assert_eq!(proposal.steps[0].output, None);
    let audits = world.audits().await;
    let input = json!({ "inbox_id": inbox_id, "models": [SMALL], "outcome": "proposed" });
    let expected = (
        "human".to_string(),
        "ok".to_string(),
        None,
        input,
        Some(proposal.id),
    );
    assert_eq!(audits, [expected]);
    assert_eq!(world.audit_models().await, [Some(SMALL.to_string())]);
    let status: String = sqlx::query_scalar("SELECT status FROM inbox_documents WHERE id = $1")
        .bind(inbox_id)
        .fetch_one(world.db().pool())
        .await
        .unwrap();
    assert_eq!(status, "pending_extraction");
    world.drop().await;
}

#[tokio::test]
async fn r5_an_invalid_small_result_escalates_to_the_large_model() {
    let world = World::new().await;
    let inbox_id = world.upload("scan.pdf", PDF).await;
    let provider = Scripted::new(vec![no_call(1), call_with(fields(), 2)]);
    let proposal = world.extract(&provider, inbox_id).await.unwrap();
    assert_eq!(provider.models(), [SMALL, LARGE]);
    let usage_rows = world.usage_rows().await;
    assert_eq!(proposal.model.as_deref(), Some(LARGE));
    assert_eq!(proposal.usage_id, Some(usage_rows[1].0));
    assert_eq!(proposal.rationale.as_deref(), Some(ALL_PASSED));
    let audits = world.audits().await;
    assert_eq!(audits[0].3["models"], json!([SMALL, LARGE]));
    assert_eq!(world.audit_models().await, [Some(LARGE.to_string())]);
    world.drop().await;
}

#[tokio::test]
async fn e1_decimal_amounts_escalate() {
    let world = World::new().await;
    let inbox_id = world.upload("scan.pdf", PDF).await;
    let decimal = with(&[("payable_cents", json!(121.0))]);
    let provider = Scripted::new(vec![call_with(decimal, 1), call_with(fields(), 2)]);
    let proposal = world.extract(&provider, inbox_id).await.unwrap();
    assert_eq!(provider.models(), [SMALL, LARGE]);
    assert_eq!(proposal.steps[0].input["fields"]["payable_cents"], 12100);
    world.drop().await;
}

#[tokio::test]
async fn r5_a_soft_failure_escalates_and_the_large_result_wins_with_its_failures() {
    let world = World::new().await;
    let inbox_id = world.upload("scan.pdf", PDF).await;
    let soft = with(&[("payable_cents", json!(99999))]);
    let large = with(&[
        ("tax_cents", json!(1)),
        ("payee_iban", json!("BE68539007547035")),
    ]);
    let provider = Scripted::new(vec![call_with(soft, 1), call_with(large.clone(), 2)]);
    let proposal = world.extract(&provider, inbox_id).await.unwrap();
    assert_eq!(provider.models(), [SMALL, LARGE]);
    assert_eq!(proposal.model.as_deref(), Some(LARGE));
    let rationale = "Failed checks: inbox_check_tax_sum, inbox_check_iban";
    assert_eq!(proposal.rationale.as_deref(), Some(rationale));
    assert_eq!(proposal.steps[0].input, step_input(inbox_id, large));
    world.drop().await;
}

#[tokio::test]
async fn r5_a_soft_small_result_is_kept_when_the_large_one_is_invalid() {
    let world = World::new().await;
    let inbox_id = world.upload("scan.pdf", PDF).await;
    let soft = with(&[("payable_cents", json!(99999))]);
    let provider = Scripted::new(vec![call_with(soft.clone(), 1), no_call(2)]);
    let proposal = world.extract(&provider, inbox_id).await.unwrap();
    let usage_rows = world.usage_rows().await;
    assert_eq!(proposal.model.as_deref(), Some(SMALL));
    assert_eq!(proposal.usage_id, Some(usage_rows[0].0));
    let rationale = "Failed checks: inbox_check_payable";
    assert_eq!(proposal.rationale.as_deref(), Some(rationale));
    assert_eq!(proposal.steps[0].input, step_input(inbox_id, soft));
    world.drop().await;
}

#[tokio::test]
async fn r5_both_invalid_fails_and_creates_no_proposal() {
    let world = World::new().await;
    let inbox_id = world.upload("scan.pdf", PDF).await;
    let hard = with(&[("currency", json!("euro"))]);
    let provider = Scripted::new(vec![no_call(1), call_with(hard, 2)]);
    let error = world.extract(&provider, inbox_id).await.unwrap_err();
    assert_eq!((error.code(), error.status_code()), (FAILED, 422));
    let message = "The document could not be read: claude-small-test: no record_fields tool \
                   call; claude-large-test: hard validation failed: currency invalid_currency";
    assert_eq!(error.to_string(), format!("unprocessable: {message}"));
    assert_eq!(world.proposal_count().await, 0);
    assert_eq!(world.usage_rows().await.len(), 2);
    let audits = world.audits().await;
    let input = json!({ "inbox_id": inbox_id, "models": [SMALL, LARGE], "outcome": FAILED });
    let expected = (
        "human".to_string(),
        "error".to_string(),
        Some(FAILED.to_string()),
        input,
        None,
    );
    assert_eq!(audits, [expected]);
    assert_eq!(world.audit_models().await, [None]);
    world.drop().await;
}

#[tokio::test]
async fn r5_demo_mode_is_refused_without_a_call() {
    let world = World::new().await;
    let inbox_id = world.upload("scan.pdf", PDF).await;
    let provider = Scripted::with_mode(Mode::Demo, Vec::new());
    assert_eq!(
        conflict_code(world.extract(&provider, inbox_id).await),
        UNAVAILABLE
    );
    assert!(provider.requests().is_empty());
    assert!(world.usage_rows().await.is_empty());
    assert!(world.audits().await.is_empty());
    world.drop().await;
}

#[tokio::test]
async fn r5_only_pending_documents_of_the_tenant_can_be_extracted() {
    let world = World::new().await;
    let provider = Scripted::new(Vec::new());
    let unknown = world.extract(&provider, Uuid::new_v4()).await;
    assert_eq!(unknown.unwrap_err(), AppError::NotFound);
    let xml = include_bytes!("../../inbox/tests/fixtures/supplier-invoice.xml");
    let received = world.upload("invoice.xml", xml).await;
    assert_eq!(
        conflict_code(world.extract(&provider, received).await),
        NOT_PENDING
    );
    let entered = world.upload("scan.pdf", PDF).await;
    let input: DocumentFields = serde_json::from_value(fields()).unwrap();
    let command = RecordInboxFields {
        inbox_id: entered,
        fields: input,
    };
    let role = MembershipRole::Member;
    execute(world.db(), world.actor(), world.tenant, role, command)
        .await
        .unwrap();
    assert_eq!(
        conflict_code(world.extract(&provider, entered).await),
        NOT_PENDING
    );
    assert!(provider.requests().is_empty());
    assert!(world.audits().await.is_empty());
    world.drop().await;
}

#[tokio::test]
async fn e2_an_open_proposal_blocks_until_it_is_rejected() {
    let world = World::new().await;
    let inbox_id = world.upload("scan.pdf", PDF).await;
    let other = world.upload("other.png", PNG).await;
    let provider = Scripted::new(vec![
        call_with(fields(), 1),
        call_with(fields(), 2),
        call_with(fields(), 3),
    ]);
    let first = world.extract(&provider, inbox_id).await.unwrap();
    assert_eq!(
        conflict_code(world.extract(&provider, inbox_id).await),
        EXTRACTION_OPEN
    );
    assert_eq!(provider.requests().len(), 1);
    world.extract(&provider, other).await.unwrap();
    let reject = RejectProposal {
        id: first.id,
        expected_version: first.version,
    };
    let role = MembershipRole::Member;
    execute(world.db(), world.actor(), world.tenant, role, reject)
        .await
        .unwrap();
    let again = world.extract(&provider, inbox_id).await.unwrap();
    assert_eq!(again.steps[0].input["inbox_id"], json!(inbox_id));
    assert_eq!(world.proposal_count().await, 3);
    world.drop().await;
}

#[tokio::test]
async fn r2_approving_the_proposal_records_ai_fields_and_e3_a_stale_one_fails() {
    let world = World::new().await;
    let inbox_id = world.upload("scan.pdf", PDF).await;
    let stale_id = world.upload("stale.png", PNG).await;
    let provider = Scripted::new(vec![call_with(fields(), 1), call_with(fields(), 2)]);
    let proposal = world.extract(&provider, inbox_id).await.unwrap();
    let stale = world.extract(&provider, stale_id).await.unwrap();
    let role = MembershipRole::Member;
    let applied = apply_proposal(world.db(), world.user, world.tenant, role, proposal.id, 1).await;
    assert_eq!(applied.unwrap().status, "applied");
    let sql = "SELECT status, fields_source FROM inbox_documents WHERE id = $1";
    let row: (String, String) = sqlx::query_as(sql)
        .bind(inbox_id)
        .fetch_one(world.db().pool())
        .await
        .unwrap();
    assert_eq!(row, ("received".to_string(), "ai".to_string()));
    let input: DocumentFields = serde_json::from_value(fields()).unwrap();
    let command = RecordInboxFields {
        inbox_id: stale_id,
        fields: input,
    };
    execute(world.db(), world.actor(), world.tenant, role, command)
        .await
        .unwrap();
    let failed = apply_proposal(world.db(), world.user, world.tenant, role, stale.id, 1).await;
    let failed = failed.unwrap();
    assert_eq!(failed.status, "failed");
    assert_eq!(failed.error_code.as_deref(), Some(NOT_PENDING.as_str()));
    world.drop().await;
}

fn expected_tool() -> ToolDef {
    ToolDef {
        name: "record_fields".into(),
        description: TOOL_DESCRIPTION.into(),
        input_schema: input_schema::<DocumentFields>(),
    }
}

#[tokio::test]
async fn r3_pdf_png_and_jpeg_become_their_blocks() {
    let world = World::new().await;
    let cases = [
        ("scan.pdf", PDF, "document", "application/pdf"),
        ("photo.png", PNG, "image", "image/png"),
        ("photo.jpg", JPEG, "image", "image/jpeg"),
    ];
    for (name, bytes, block, media_type) in cases {
        let inbox_id = world.upload(name, bytes).await;
        let provider = Scripted::new(vec![call_with(fields(), 1)]);
        world.extract(&provider, inbox_id).await.unwrap();
        let request = provider.requests().remove(0);
        assert_eq!(request.model, SMALL);
        assert_eq!(request.max_tokens, 4096);
        assert_eq!(request.system, SYSTEM);
        assert_eq!(request.tools, [expected_tool()]);
        assert_eq!(request.messages.len(), 1);
        assert_eq!(request.messages[0].role, "user");
        let source =
            json!({ "type": "base64", "media_type": media_type, "data": STANDARD.encode(bytes) });
        let expected = [
            json!({ "type": block, "source": source }),
            json!({ "type": "text", "text": USER_TEXT }),
        ];
        assert_eq!(request.messages[0].content, expected);
    }
    assert_eq!(
        file_block("text/plain", b"x"),
        Err(AppError::UnsupportedMediaType)
    );
    world.drop().await;
}

#[test]
fn r3_the_instruction_states_the_rules() {
    for part in [
        "purchase invoice or receipt",
        "record_fields exactly once",
        "integer cents",
        "ISO dates",
        "Never invent a value",
        "leave optional fields empty",
    ] {
        assert!(SYSTEM.contains(part), "{part}");
    }
    assert_eq!(USER_TEXT, "Read this document and call record_fields once.");
}

#[tokio::test]
async fn r3_the_request_carries_no_tenant_or_user_data() {
    let world = World::new().await;
    let inbox_id = world.upload("scan.pdf", PDF).await;
    let provider = Scripted::new(vec![no_call(1), call_with(fields(), 2)]);
    world.extract(&provider, inbox_id).await.unwrap();
    let requests = provider.requests();
    assert_eq!(requests.len(), 2);
    for request in requests {
        let text = serde_json::to_string(&request).unwrap();
        let tenant = world.tenant.as_uuid().to_string();
        let user = world.user.as_uuid().to_string();
        for secret in [
            ORG_NAME,
            ORG_EMAIL,
            ORG_COC,
            "ann@example.com",
            "Ann",
            "atelier",
        ] {
            assert!(!text.contains(secret), "{secret}");
        }
        for id in [tenant, user, inbox_id.to_string()] {
            assert!(!text.contains(&id), "{id}");
        }
    }
    world.drop().await;
}

#[tokio::test]
async fn r5_usage_is_recorded_per_call_even_when_the_provider_fails() {
    let world = World::new().await;
    let inbox_id = world.upload("scan.pdf", PDF).await;
    let provider = Scripted::new(vec![no_call(1), call_with(fields(), 2)]);
    world.extract(&provider, inbox_id).await.unwrap();
    let rows = world.usage_rows().await;
    let one = usage(1);
    let two = usage(2);
    let shape = |row: &(Uuid, String, String, i32, i64, i64, i64, i64)| {
        (
            row.1.clone(),
            row.2.clone(),
            row.3,
            row.4,
            row.5,
            row.6,
            row.7,
        )
    };
    let expected = [
        (
            "live".into(),
            SMALL.into(),
            1,
            i64::try_from(one.input_tokens).unwrap(),
            i64::try_from(one.output_tokens).unwrap(),
            1,
            2,
        ),
        (
            "live".into(),
            LARGE.into(),
            1,
            i64::try_from(two.input_tokens).unwrap(),
            i64::try_from(two.output_tokens).unwrap(),
            2,
            4,
        ),
    ];
    assert_eq!(rows.iter().map(shape).collect::<Vec<_>>(), expected);
    let other = world.upload("other.png", PNG).await;
    let failing = Scripted::new(vec![Err(AppError::Unavailable)]);
    let error = world.extract(&failing, other).await.unwrap_err();
    assert_eq!(error, AppError::Unavailable);
    let rows = world.usage_rows().await;
    assert_eq!(
        shape(&rows[2]),
        ("live".into(), SMALL.into(), 0, 0, 0, 0, 0)
    );
    let audits = world.audits().await;
    let input = json!({ "inbox_id": other, "models": [SMALL], "outcome": "unavailable" });
    let expected = (
        "human".to_string(),
        "error".to_string(),
        Some("unavailable".into()),
        input,
        None,
    );
    assert_eq!(audits[1], expected);
    assert_eq!(world.proposal_count().await, 1);
    world.drop().await;
}

#[tokio::test]
async fn r5_the_proposal_is_created_by_the_ai_for_the_caller() {
    let world = World::new().await;
    let inbox_id = world.upload("scan.pdf", PDF).await;
    let provider = Scripted::new(vec![call_with(fields(), 1)]);
    let proposal = world.extract(&provider, inbox_id).await.unwrap();
    let sql = "SELECT actor_kind FROM audit_log WHERE command = 'ai.create_proposal'";
    let kind: String = sqlx::query_scalar(sql)
        .fetch_one(world.db().pool())
        .await
        .unwrap();
    assert_eq!(kind, "ai");
    assert_eq!(proposal.created_by, world.user);
    let other = world.upload("other.png", PNG).await;
    let provider = Scripted::new(vec![call_with(fields(), 2)]);
    let denied = world
        .extract_as(&provider, MembershipRole::ReadOnly, other)
        .await;
    assert_eq!(denied.unwrap_err().code(), "permission_denied");
    assert_eq!(world.proposal_count().await, 1);
    world.drop().await;
}
