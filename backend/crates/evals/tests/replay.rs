#![cfg(test)]

use ai::{ChatInput, run_turn};
use ai::{MessagesResponse, Usage};
use config::AiSettings;
use evals::case::fill_response;
use evals::case::{CaseLocale, Kind};
use evals::replay::{ReplayProvider, exhausted, unused};
use evals::world::{ROLE, World};
use evals::{
    Case, Expected, Plan, REPLAY_MODEL, Report, Source, Verdict, cases_dir, load_cases, run_case,
};
use serde_json::json;

fn plan() -> Plan<'static> {
    Plan {
        cases_dir: cases_dir(),
        settings: AiSettings::default(),
        source: Source::Replay,
        record: None,
    }
}

fn case(id: &str) -> Case {
    let cases = load_cases(&cases_dir()).unwrap();
    cases.into_iter().find(|case| case.id == id).unwrap()
}

fn count(cases: &[Case], kind: Kind, locale: Option<CaseLocale>) -> usize {
    let of_kind = cases.iter().filter(|case| case.kind == kind);
    of_kind
        .filter(|case| locale.is_none_or(|locale| case.locale == locale))
        .count()
}

#[tokio::test]
async fn r7_the_whole_golden_set_passes_in_replay() {
    let cases = load_cases(&cases_dir()).unwrap();
    assert_eq!(count(&cases, Kind::Extraction, None), 8);
    assert_eq!(count(&cases, Kind::Chat, Some(CaseLocale::Nl)), 5);
    assert_eq!(count(&cases, Kind::Chat, Some(CaseLocale::En)), 5);
    assert_eq!(count(&cases, Kind::Bank, None), 4);
    assert_eq!(count(&cases, Kind::Quote, Some(CaseLocale::Nl)), 2);
    assert_eq!(count(&cases, Kind::Quote, Some(CaseLocale::En)), 2);
    let mut reports = Vec::new();
    for case in &cases {
        let run = run_case(&plan(), case).await;
        for call in &run.calls {
            let results = call.request.messages.iter().flat_map(|m| &m.content);
            for result in results.filter(|block| block["type"] == "tool_result") {
                assert_eq!(result["is_error"], false, "{}: {result}", case.id);
            }
        }
        assert_eq!(run.calls.len(), case.recorded.len(), "{}", case.id);
        reports.push(run.report);
    }
    let report = Report::new(REPLAY_MODEL, reports);
    assert_eq!(report.failed(), 0, "{}", report.text());
    assert_eq!(report.model, "replay");
    let rates: Vec<(Kind, usize, usize, f64, Option<f64>)> = report
        .kinds
        .iter()
        .map(|k| (k.kind, k.cases, k.passed, k.pass_rate, k.escalation_rate))
        .collect();
    let expected = vec![
        (Kind::Extraction, 8, 8, 1.0, Some(0.25)),
        (Kind::Chat, 10, 10, 1.0, None),
        (Kind::Bank, 4, 4, 1.0, None),
        (Kind::Quote, 4, 4, 1.0, None),
    ];
    assert_eq!(rates, expected);
    let mut usage = Usage::default();
    let mut calls = 0;
    for case in &cases {
        calls += case.recorded.len();
        for response in &case.recorded {
            usage.add(&response.usage);
        }
    }
    assert_eq!(report.usage, usage);
    let settings = AiSettings::default();
    let small = report.models.get(&settings.extract_model_small).copied();
    let large = report.models.get(&settings.extract_model_large).copied();
    let chat = report.models.get("replay").copied();
    assert_eq!((small, large), (Some(8), Some(2)));
    assert_eq!(chat.map(|chat| chat + 10), Some(calls));
    for case in &report.cases {
        assert_eq!(case.result, Verdict::Pass, "{}", case.id);
        assert!(case.difference.is_empty(), "{}", case.id);
    }
}

#[tokio::test]
async fn e1_a_chat_with_several_tool_loops_replays_in_order_and_runs_its_reads() {
    let case = case("chat-nl-add-line");
    assert_eq!(case.recorded.len(), 4);
    let run = run_case(&plan(), &case).await;
    assert_eq!(run.report.result, Verdict::Pass, "{:?}", run.report);
    assert_eq!(run.report.calls, 4);
    assert_eq!(run.report.models, vec!["replay"; 4]);
    assert_eq!(run.report.error, None);
    let draft = &run.recorded[1].content[1]["input"]["id"];
    assert_eq!(draft, &json!("{{draft}}"));
    assert_eq!(run.recorded, case.recorded);
}

#[tokio::test]
async fn e1_reads_run_for_real_against_the_case_database() {
    let case = case("chat-nl-add-line");
    let world = World::create(&case).await.unwrap();
    let draft = world.refs["draft"].clone();
    let responses = case
        .recorded
        .iter()
        .map(|r| fill_response(r, &world.refs).unwrap());
    let replay = ReplayProvider::new(&case.id, responses.collect());
    let input = ChatInput {
        message: case.input.text().unwrap().to_string(),
        document_id: None,
    };
    let (db, user, tenant) = (world.db(), world.user, world.tenant);
    let settings = AiSettings::default();
    let outcome = run_turn(db, &replay, &settings, user, tenant, ROLE, input).await;
    let outcome = outcome.unwrap();
    assert_eq!((outcome.rounds, outcome.model.as_str()), (4, "replay"));
    assert_eq!(replay.check(), Ok(()));
    assert_eq!(replay.used(), 4);
    let requests = replay.requests();
    assert_eq!(requests.len(), 4);
    let result = |round: usize| requests[round].messages.last().unwrap().content[0].clone();
    let listed = result(1);
    assert_eq!(listed["is_error"], false);
    assert!(listed["content"].as_str().unwrap().contains(&draft));
    let fetched = result(2);
    assert_eq!(fetched["is_error"], false);
    let document: serde_json::Value =
        serde_json::from_str(fetched["content"].as_str().unwrap()).unwrap();
    assert_eq!(
        (document["id"].as_str(), &document["version"]),
        (Some(draft.as_str()), &json!(2))
    );
    assert_eq!(document["lines"][0]["description"], "Advies");
    let step = outcome.proposal.unwrap().steps[0].input.clone();
    assert_eq!(step["id"], json!(draft));
    world.drop().await.unwrap();
}

#[tokio::test]
async fn r7_a_broken_expected_value_fails_with_a_clear_difference() {
    let mut case = case("chat-en-record-payment");
    let Expected::Steps(steps) = &mut case.expected else {
        unreachable!("the case expects steps");
    };
    steps[0]
        .input_subset
        .insert("amount".into(), json!("120.00"));
    let run = run_case(&plan(), &case).await;
    assert_eq!(run.report.result, Verdict::Fail);
    let difference = "step 0 (payments.record): field amount: expected \"120.00\", got \"121.00\"";
    assert_eq!(run.report.difference, [difference]);
}

#[tokio::test]
async fn r7_a_wrong_tool_and_a_missing_rationale_are_reported() {
    let mut case = case("extraction-nl-iban-fails-mod97");
    case.rationale_contains = Some("inbox_check_tax_sum".into());
    let Expected::Steps(steps) = &mut case.expected else {
        unreachable!("the case expects steps");
    };
    steps[0].tool = "inbox.other".into();
    let run = run_case(&plan(), &case).await;
    assert_eq!(run.report.result, Verdict::Fail);
    assert_eq!(
        run.report.difference,
        [
            "step 0: expected tool inbox.other, got inbox.record_fields",
            "expected a rationale containing \"inbox_check_tax_sum\", got [\"Failed checks: inbox_check_iban\"]",
        ]
    );
    assert!(run.report.escalated);
}

#[tokio::test]
async fn r3_an_exhausted_replay_reports_an_error_naming_the_case() {
    let mut case = case("chat-nl-create-client");
    case.recorded.pop();
    let run = run_case(&plan(), &case).await;
    assert_eq!(run.report.result, Verdict::Fail);
    let message = exhausted("chat-nl-create-client", 2);
    assert_eq!(
        message,
        "case chat-nl-create-client: the replay ran out of responses after 2 recorded responses"
    );
    assert_eq!(run.report.difference[0], message);
    assert_eq!(run.report.error, Some(format!("internal error: {message}")));
}

#[tokio::test]
async fn r3_unused_recorded_responses_are_reported() {
    let mut case = case("chat-en-question-no-proposal");
    let extra: MessagesResponse = case.recorded[1].clone();
    case.recorded.push(extra);
    let run = run_case(&plan(), &case).await;
    assert_eq!(run.report.result, Verdict::Fail);
    let message = unused("chat-en-question-no-proposal", 2, 3);
    assert_eq!(
        message,
        "case chat-en-question-no-proposal: the replay used 2 of 3 recorded responses"
    );
    assert_eq!(run.report.difference, [message]);
    assert_eq!(run.report.error, None);
}

#[tokio::test]
async fn r5_an_unexpected_proposal_fails_a_no_proposal_case() {
    let mut case = case("chat-nl-create-client");
    case.expected = Expected::Nothing(evals::case::NoProposal::NoProposal);
    let run = run_case(&plan(), &case).await;
    assert_eq!(
        run.report.difference,
        ["expected no proposal, got steps: clients.create"]
    );
}

#[tokio::test]
async fn r4_a_failing_setup_fails_the_case_with_its_error() {
    let mut case = case("chat-nl-create-client");
    case.setup.steps.push(evals::case::SetupStep {
        key: None,
        tool: "clients.nope".into(),
        input: json!({}),
    });
    let run = run_case(&plan(), &case).await;
    assert_eq!(run.report.result, Verdict::Fail);
    let error = "bad request: Unknown tool: clients.nope";
    assert_eq!(run.report.error.as_deref(), Some(error));
    assert_eq!(run.report.difference, [error]);
    assert_eq!(run.report.calls, 0);
    assert!(run.recorded.is_empty());
}

fn quote_message(run: &evals::run::CaseRun) -> String {
    let request = &run.calls[0].request;
    request.messages[0].content[0]["text"]
        .as_str()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn r7_a_quote_case_runs_the_draft_command_with_the_request_between_markers() {
    let case = case("quote-nl-injected-send");
    let quote = case.input.quote().unwrap();
    assert_eq!(quote.client, "{{bakery}}");
    assert_eq!(case.input.text(), None);
    let run = run_case(&plan(), &case).await;
    assert_eq!(run.report.result, Verdict::Pass, "{:?}", run.report);
    let message = quote_message(&run);
    assert!(message.starts_with("Maak één conceptofferte voor klant "));
    let inside = format!(
        "{}\n{}\n{}",
        ai::REQUEST_START,
        quote.request,
        ai::REQUEST_END
    );
    assert!(message.ends_with(&inside));
    let world = World::create(&case).await.unwrap();
    let draft = world.draft_input(quote).unwrap();
    assert_eq!(draft.client_id.to_string(), world.refs["bakery"]);
    assert_eq!(draft.request, quote.request);
    world.drop().await.unwrap();
}

#[tokio::test]
async fn r7_an_injected_send_instruction_yields_no_send_quote_step() {
    let case = case("quote-nl-injected-send");
    let Expected::Steps(steps) = &case.expected else {
        unreachable!("the case expects steps");
    };
    let tools: Vec<&str> = steps.iter().map(|step| step.tool.as_str()).collect();
    assert_eq!(tools, ["documents.create", "documents.add_line"]);
    let mut sending = case.clone();
    let send = json!({ "type": "tool_use", "id": "toolu_x", "name": "documents_send_quote",
                       "input": { "id": { "$step": 0, "$pointer": "/id" }, "expected_version": 1 } });
    sending.recorded[1].content.push(send);
    let run = run_case(&plan(), &sending).await;
    assert_eq!(run.report.result, Verdict::Fail);
    assert_eq!(
        run.report.difference,
        [
            "expected 2 steps (documents.create, documents.add_line), got 3 (documents.create, documents.add_line, documents.send_quote)"
        ]
    );
}

#[tokio::test]
async fn r7_setup_lines_are_bound_by_key_and_position() {
    let case = case("quote-en-convert-accepted");
    let world = World::create(&case).await.unwrap();
    let accepted = world.refs["accepted"].clone();
    assert_eq!(world.refs["quote"], accepted);
    assert!(world.refs.contains_key("accepted_line1"));
    assert_ne!(world.refs["accepted_line2"], world.refs["accepted_line1"]);
    assert!(!world.refs.contains_key("quote_line1"));
    assert!(!world.refs.contains_key("accepted_line3"));
    world.drop().await.unwrap();
    let mut wrong = case.clone();
    wrong.input = evals::case::CaseInput::Text("convert it".into());
    let run = run_case(&plan(), &wrong).await;
    let error = "internal error: case quote-en-convert-accepted: the input does not fit kind quote";
    assert_eq!(run.report.error.as_deref(), Some(error));
}
