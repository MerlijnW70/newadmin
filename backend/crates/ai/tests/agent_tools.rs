#![cfg(test)]

use ai::agent::step_note;
use ai::demo::DEMO_TEXT_NL;
use ai::{DemoProvider, Mode, to_api};
use kernel::MembershipRole as R;
use serde_json::{Value, json};
use support::agent::{World, client_input, names, reference};
use support::{Scripted, end, tool_use, usage};
use tools::tools_for;

pub mod support;

#[tokio::test]
async fn e1_a_demo_turn_answers_in_dutch_and_changes_nothing() {
    let w = World::new().await;
    let outcome = w
        .turn(&DemoProvider, R::Owner, "Maak een factuur")
        .await
        .unwrap();
    assert_eq!(outcome.mode, Mode::Demo);
    assert_eq!(outcome.model, "demo");
    assert_eq!(outcome.reply, DEMO_TEXT_NL);
    assert_eq!((outcome.proposal, outcome.proposal_error), (None, None));
    assert_eq!((outcome.rounds, outcome.limit_reached), (1, false));
    assert_eq!(outcome.usage, usage(0));
    assert_eq!(w.usage_rows().await, [w.row("demo", "demo", 1, usage(0))]);
    for table in ["clients", "documents", "ai_proposals", "audit_log"] {
        assert_eq!(w.count(table).await, 0, "{table}");
    }
    w.drop().await;
}

#[tokio::test]
async fn e2_read_tools_run_and_content_is_sent_back_unchanged() {
    let w = World::new().await;
    w.human("clients.create", client_input()).await;
    let audit = w.count("audit_log").await;
    let script = Scripted::new(vec![
        tool_use("tu_1", "clients_list", json!({})),
        end(&["One client."]),
    ]);
    let outcome = w
        .turn(&script, R::Owner, "  How many clients?  ")
        .await
        .unwrap();
    let requests = script.requests();
    assert_eq!(requests.len(), 2);
    let first = &requests[0];
    assert_eq!(
        (first.model.as_str(), first.max_tokens),
        ("scripted-model", 4096)
    );
    assert!(first.system.contains("Fictional Ledger BV"));
    assert!(first.system.lines().any(|line| line == "locale: nl"));
    assert_eq!(
        first.messages[0].content,
        [json!({ "type": "text", "text": "How many clients?" })]
    );
    let expected: Vec<String> = tools_for(R::Owner).iter().map(|s| to_api(s.name)).collect();
    assert_eq!(names(first), expected);
    assert_eq!(
        first.tools[0].description,
        tools_for(R::Owner)[0].description
    );
    assert_eq!(
        first.tools[0].input_schema,
        tools_for(R::Owner)[0].input_schema
    );
    let second = &requests[1];
    assert_eq!(second.messages.len(), 3);
    assert_eq!(second.messages[1].role, "assistant");
    assert_eq!(
        second.messages[1].content,
        tool_use("tu_1", "clients_list", json!({})).unwrap().content
    );
    assert_eq!(second.messages[1].content[0]["signature"], "sig-tu_1");
    assert_eq!(second.messages[2].role, "user");
    let results = &second.messages[2].content;
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["type"], "tool_result");
    assert_eq!(results[0]["tool_use_id"], "tu_1");
    assert_eq!(results[0]["is_error"], false);
    let listed: Value = serde_json::from_str(results[0]["content"].as_str().unwrap()).unwrap();
    assert_eq!(listed["clients"][0]["name"], "Fictional Bakery BV");
    assert_eq!((outcome.rounds, outcome.limit_reached), (2, false));
    assert_eq!(outcome.reply, "One client.");
    assert_eq!(
        (outcome.mode, outcome.model.as_str()),
        (Mode::Live, "scripted-model")
    );
    assert_eq!(outcome.proposal, None);
    assert_eq!(w.count("ai_proposals").await, 0);
    assert_eq!(w.count("audit_log").await, audit);
    assert_eq!(outcome.usage, usage(2));
    let row = w.row("live", "scripted-model", 2, usage(2));
    assert_eq!(w.usage_rows().await, [row]);
    w.drop().await;
}

#[tokio::test]
async fn e3_write_calls_become_one_pending_proposal() {
    let w = World::new().await;
    let document = json!({ "kind": "invoice", "header": { "client_id": reference(0) } });
    let script = Scripted::new(vec![
        tool_use("tu_1", "clients_create", client_input()),
        tool_use("tu_2", "documents_create", document.clone()),
        end(&["I prepared a client", "and an invoice."]),
    ]);
    let outcome = w
        .turn(&script, R::Owner, "Invoice the bakery")
        .await
        .unwrap();
    let requests = script.requests();
    assert_eq!(requests[1].messages[2].content[0]["content"], step_note(0));
    assert_eq!(requests[1].messages[2].content[0]["is_error"], false);
    assert_eq!(requests[2].messages[4].content[0]["content"], step_note(1));
    assert_eq!(
        step_note(1),
        "Recorded as step 1 of the proposal. It runs only after the user approves. Its output is \
         not available now; reference it as {\"$step\": 1, \"$pointer\": \"/id\"}."
    );
    assert_eq!(outcome.reply, "I prepared a client\n\nand an invoice.");
    assert_eq!(outcome.proposal_error, None);
    let proposal = outcome.proposal.unwrap();
    assert_eq!(proposal.status, "pending");
    assert_eq!(proposal.summary, outcome.reply);
    assert_eq!(proposal.created_by, w.owner);
    let steps: Vec<(&str, &Value)> = proposal
        .steps
        .iter()
        .map(|s| (s.tool.as_str(), &s.input))
        .collect();
    assert_eq!(
        steps,
        [
            ("clients.create", &client_input()),
            ("documents.create", &document)
        ]
    );
    assert_eq!(
        (w.count("clients").await, w.count("documents").await),
        (0, 0)
    );
    let (id, version) = (proposal.id, proposal.version);
    let applied = proposals::apply_proposal(w.db(), w.owner, w.org, R::Owner, id, version).await;
    assert_eq!(applied.unwrap().status, "applied");
    assert_eq!(
        (w.count("clients").await, w.count("documents").await),
        (1, 1)
    );
    let kinds: Vec<String> =
        sqlx::query_scalar("SELECT actor_kind FROM audit_log WHERE command = 'ai.create_proposal'")
            .fetch_all(w.db().pool())
            .await
            .unwrap();
    assert_eq!(kinds, ["ai"]);
    w.drop().await;
}

#[tokio::test]
async fn e4_bad_tool_calls_give_error_results_and_the_loop_continues() {
    let w = World::new().await;
    let mut both = tool_use("tu_1", "clients_destroy", json!({})).unwrap();
    both.content.push(json!({ "type": "tool_use", "id": "tu_2", "name": "clients_get", "input": { "id": "nope" } }));
    let script = Scripted::new(vec![Ok(both), end(&["Sorry."])]);
    let outcome = w.turn(&script, R::Owner, "Look up a client").await.unwrap();
    let results = &script.requests()[1].messages[2].content;
    assert_eq!(results.len(), 2);
    assert_eq!(
        (
            results[0]["tool_use_id"].as_str(),
            results[0]["content"].as_str()
        ),
        (Some("tu_1"), Some("unknown_tool"))
    );
    assert_eq!(results[0]["is_error"], true);
    assert_eq!(results[1]["tool_use_id"], "tu_2");
    assert_eq!(results[1]["is_error"], true);
    let content = results[1]["content"].as_str().unwrap();
    assert!(
        content.starts_with("invalid_tool_input: ") && !content.contains("bad request"),
        "{content}"
    );
    assert_eq!((outcome.rounds, outcome.reply.as_str()), (2, "Sorry."));
    assert_eq!(outcome.proposal, None);
    w.drop().await;
}

#[tokio::test]
async fn e5_the_loop_stops_after_eight_rounds() {
    let w = World::new().await;
    let mut script = Scripted::new(Vec::new());
    script.fallback = Some(tool_use("tu_loop", "clients_list", json!({})).unwrap());
    let outcome = w.turn(&script, R::Owner, "Keep listing").await.unwrap();
    assert_eq!(script.requests().len(), 8);
    assert_eq!((outcome.rounds, outcome.limit_reached), (8, true));
    assert_eq!(outcome.reply, "Looking.");
    assert_eq!(outcome.usage, usage(8));
    let row = w.row("live", "scripted-model", 8, usage(8));
    assert_eq!(w.usage_rows().await, [row]);
    w.drop().await;
}
