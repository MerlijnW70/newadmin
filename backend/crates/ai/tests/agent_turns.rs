#![cfg(test)]

use ai::{DemoProvider, to_api};
use commands::execute;
use kernel::{Actor, ActorKind, AppError, MembershipRole as R, TenantId};
use proposals::{AcknowledgeProposal, Proposal, list_proposals};
use serde_json::json;
use support::agent::{World, chat, client_input, names, one, reference};
use support::{Scripted, end, tool_use, usage};
use tools::{Effect, tools_for};
use uuid::Uuid;

pub mod support;

#[tokio::test]
async fn e6_a_read_only_member_gets_read_tools_and_a_refused_proposal() {
    let w = World::new().await;
    let script = Scripted::new(vec![
        tool_use("tu_1", "clients_create", client_input()),
        end(&[]),
    ]);
    let outcome = w.turn(&script, R::ReadOnly, "Add a client").await.unwrap();
    let offered = tools_for(R::ReadOnly);
    assert!(offered.iter().all(|spec| spec.effect == Effect::Read));
    assert!(!offered.iter().any(|spec| spec.effect == Effect::Write));
    let expected: Vec<String> = offered.iter().map(|spec| to_api(spec.name)).collect();
    assert_eq!(names(&script.requests()[0]), expected);
    assert!(
        script.requests()[0]
            .system
            .lines()
            .any(|line| line == "locale: en")
    );
    assert_eq!(outcome.proposal, None);
    assert_eq!(outcome.proposal_error.as_deref(), Some("permission_denied"));
    assert_eq!(outcome.reply, "");
    assert_eq!(
        (w.count("clients").await, w.count("ai_proposals").await),
        (0, 0)
    );
    w.drop().await;
}

#[tokio::test]
async fn e7_a_provider_error_fails_the_turn_but_keeps_the_usage() {
    let w = World::new().await;
    let script = Scripted::new(vec![
        tool_use("tu_1", "clients_list", json!({})),
        Err(AppError::Unavailable),
    ]);
    let error = w.turn(&script, R::Owner, "List").await.unwrap_err();
    assert_eq!(error, AppError::Unavailable);
    let row = w.row("live", "scripted-model", 1, usage(1));
    assert_eq!(w.usage_rows().await, [row]);
    w.drop().await;
}

#[tokio::test]
async fn r7_summaries_fall_back_and_are_cut_and_validation_errors_are_returned() {
    let w = World::new().await;
    let long = "x".repeat(600);
    let script = Scripted::new(vec![
        tool_use("tu_1", "clients_create", client_input()),
        end(&[&long]),
    ]);
    let outcome = w.turn(&script, R::Owner, "Add").await.unwrap();
    assert_eq!(outcome.proposal.unwrap().summary, "x".repeat(500));
    let script = Scripted::new(vec![
        tool_use("tu_1", "clients_create", client_input()),
        end(&["  "]),
    ]);
    let outcome = w.turn(&script, R::Owner, "Add").await.unwrap();
    assert_eq!(outcome.proposal.unwrap().summary, "AI proposal");
    let bad = json!({ "kind": "invoice", "header": { "client_id": reference(3) } });
    let script = Scripted::new(vec![
        tool_use("tu_1", "documents_create", bad),
        end(&["Done."]),
    ]);
    let outcome = w.turn(&script, R::Owner, "Add").await.unwrap();
    assert_eq!(
        (outcome.proposal, outcome.proposal_error.as_deref()),
        (None, Some("validation_failed"))
    );
    w.drop().await;
}

#[tokio::test]
async fn r7_message_length_and_document_context() {
    let w = World::new().await;
    for message in ["", "   ", &"m".repeat(4001)] {
        let error = w.turn(&DemoProvider, R::Owner, message).await.unwrap_err();
        let AppError::Validation { fields } = &error else {
            panic!("expected AppError::Validation, got {error:?}")
        };
        assert_eq!(
            (fields[0].field.as_str(), fields[0].code.as_str()),
            ("message", "invalid_length")
        );
    }
    assert!(
        w.turn(&DemoProvider, R::Owner, &"m".repeat(4000))
            .await
            .is_ok()
    );
    let sql = "INSERT INTO organizations (name, slug) VALUES ('Other BV', 'other-bv') RETURNING id";
    let other = TenantId::from_uuid(one(w.db(), sql).await);
    let client = w.human("clients.create", client_input()).await;
    let document = w
        .human(
            "documents.create",
            json!({ "kind": "invoice", "header": { "client_id": client["id"] } }),
        )
        .await;
    let script = Scripted::new(vec![end(&["Seen."])]);
    let id = Uuid::parse_str(document["id"].as_str().unwrap()).unwrap();
    w.turn_with(&script, w.owner, w.org, R::Owner, chat("Explain", Some(id)))
        .await
        .unwrap();
    let system = &script.requests()[0].system;
    assert!(
        system.contains("\n## Document in context\n{\"")
            && system.contains(&format!("\"id\":\"{id}\"")),
        "{system}"
    );
    for (org, document) in [(w.org, Uuid::new_v4()), (other, id)] {
        let input = chat("Explain", Some(document));
        let error = w
            .turn_with(&DemoProvider, w.owner, org, R::Owner, input)
            .await;
        assert_eq!(error.unwrap_err(), AppError::NotFound);
    }
    w.drop().await;
}

#[tokio::test]
async fn e1_e2_the_policy_settles_the_turn_proposal() {
    let w = World::new().await;
    let sql = "WITH a AS (INSERT INTO ai_autonomy (organization_id) VALUES ($1)) \
               INSERT INTO ai_tool_autonomy (organization_id, tool, level) \
               VALUES ($1, 'clients.create', 'autonomous'), ($1, 'documents.create', 'notify')";
    let policy = sqlx::query(sql).bind(w.org.as_uuid());
    policy.execute(w.db().pool()).await.unwrap();
    let view = |p: &Proposal| json!([p.status, p.approval, p.policy_version, p.decided_by]);
    let client = ("clients_create", client_input());
    let e1 = w.settled(std::slice::from_ref(&client)).await;
    assert_eq!(view(&e1), json!(["applied", "auto_approved", 1, null]));
    assert_eq!(w.count("clients").await, 1);
    let sql = "SELECT string_agg(actor_kind || ':' || command, ' ' ORDER BY id) FROM audit_log";
    let audit = sqlx::query_scalar::<_, String>(sql).fetch_one(w.db().pool());
    let kinds = "ai:ai.create_proposal ai:clients.create ai:ai.apply_proposal";
    assert_eq!(audit.await.unwrap(), kinds);
    let doc = json!({ "kind": "invoice", "header": { "client_id": reference(0) } });
    let e2 = w.settled(&[client, ("documents_create", doc)]).await;
    assert_eq!(view(&e2), view(&e1));
    assert!(e1.acknowledged_at.is_some() && e2.acknowledged_at.is_none());
    let attention = || list_proposals(w.db(), w.org, None, Some(true), None);
    let ids: Vec<Uuid> = attention().await.unwrap().iter().map(|p| p.id).collect();
    assert_eq!(ids, [e2.id]);
    let ack = json!({ "id": e2.id, "expected_version": e2.version });
    let ack: AcknowledgeProposal = serde_json::from_value(ack).unwrap();
    let actor = Actor {
        user_id: w.owner,
        kind: ActorKind::Human,
    };
    let done = execute(w.db(), actor, w.org, R::Owner, ack).await;
    assert_eq!(done.unwrap().approval, "auto_approved");
    assert_eq!(attention().await.unwrap(), []);
    w.drop().await;
}
