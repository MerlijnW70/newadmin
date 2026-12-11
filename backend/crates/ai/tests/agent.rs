#![cfg(test)]

pub mod support;

use ai::agent::step_note;
use ai::demo::DEMO_TEXT_NL;
use ai::{
    ChatInput, ChatOutcome, DemoProvider, MessagesRequest, Mode, Provider, Usage, run_turn, to_api,
};
use commands::execute;
use config::AiSettings;
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId, UserId};
use proposals::{AcknowledgeProposal, Proposal, list_proposals};
use serde_json::{Value, json};
use support::{Scripted, end, tool_use, usage};
use tools::{Effect, dispatch, tools_for};
use uuid::Uuid;

async fn one(db: &Db, sql: &str) -> Uuid {
    sqlx::query_scalar(sql).fetch_one(db.pool()).await.unwrap()
}

fn names(request: &MessagesRequest) -> Vec<String> {
    request.tools.iter().map(|t| t.name.clone()).collect()
}

fn chat(message: &str, document_id: Option<Uuid>) -> ChatInput {
    let message = message.into();
    ChatInput {
        message,
        document_id,
    }
}

struct World {
    test_db: TestDb,
    org: TenantId,
    owner: UserId,
    reader: UserId,
}

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let sql = "INSERT INTO organizations (name, slug, default_locale) \
                   VALUES ('Fictional Ledger BV', 'fictional-ledger', 'en') RETURNING id";
        let org = one(test_db.db(), sql).await;
        let mut users = Vec::new();
        for (email, locale, role) in [("ann", "nl", "owner"), ("rob", "en", "readonly")] {
            let sql = format!(
                "WITH u AS (INSERT INTO users (email, display_name, locale) \
                 VALUES ('{email}@x.test', 'U', '{locale}') RETURNING id) \
                 INSERT INTO memberships (organization_id, user_id, role) \
                 SELECT '{org}', id, '{role}' FROM u RETURNING user_id"
            );
            users.push(UserId::from_uuid(one(test_db.db(), &sql).await));
        }
        World {
            org: TenantId::from_uuid(org),
            owner: users[0],
            reader: users[1],
            test_db,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn turn(&self, p: &dyn Provider, role: R, message: &str) -> AppResult<ChatOutcome> {
        let user = [self.owner, self.reader][usize::from(role == R::ReadOnly)];
        self.turn_with(p, user, self.org, role, chat(message, None))
            .await
    }

    async fn turn_with(
        &self,
        p: &dyn Provider,
        user: UserId,
        org: TenantId,
        role: R,
        input: ChatInput,
    ) -> AppResult<ChatOutcome> {
        let settings = AiSettings {
            max_tokens: 4096,
            ..AiSettings::default()
        };
        run_turn(self.db(), p, &settings, user, org, role, input).await
    }

    async fn settled(&self, calls: &[(&str, Value)]) -> Proposal {
        let calls = calls
            .iter()
            .map(|(name, input)| tool_use("tu", name, input.clone()));
        let mut script: Vec<_> = calls.collect();
        script.push(end(&["Done."]));
        let outcome = self.turn(&Scripted::new(script), R::Owner, "Add").await;
        outcome.unwrap().proposal.unwrap()
    }

    async fn human(&self, tool: &str, input: Value) -> Value {
        let actor = Actor {
            user_id: self.owner,
            kind: ActorKind::Human,
        };
        dispatch(self.db(), actor, self.org, R::Owner, tool, input)
            .await
            .unwrap()
    }

    async fn count(&self, table: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table}");
        sqlx::query_scalar(&sql)
            .fetch_one(self.db().pool())
            .await
            .unwrap()
    }

    async fn usage_rows(&self) -> Vec<Value> {
        let sql = "SELECT (to_jsonb(u) - 'id' - 'created_at')::text FROM ai_usage u";
        let rows: Vec<String> = sqlx::query_scalar(sql)
            .fetch_all(self.db().pool())
            .await
            .unwrap();
        rows.iter()
            .map(|r| serde_json::from_str(r).unwrap())
            .collect()
    }

    fn row(&self, mode: &str, model: &str, rounds: u32, usage: Usage) -> Value {
        let mut row = serde_json::to_value(usage).unwrap();
        let extra = json!({ "organization_id": self.org, "user_id": self.owner, "mode": mode });
        row.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        row["model"] = json!(model);
        row["rounds"] = json!(rounds);
        row
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn client_input() -> Value {
    json!({ "input": { "kind": "company", "name": "Fictional Bakery BV" } })
}

fn reference(step: u64) -> Value {
    json!({ "$step": step, "$pointer": "/id" })
}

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
            unreachable!("{error:?}")
        };
        assert_eq!(
            (fields[0].field.as_str(), fields[0].code),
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
        user_id: w.reader,
        kind: ActorKind::Human,
    };
    let done = execute(w.db(), actor, w.org, R::ReadOnly, ack).await;
    assert_eq!(done.unwrap().approval, "auto_approved");
    assert_eq!(attention().await.unwrap(), []);
    w.drop().await;
}
