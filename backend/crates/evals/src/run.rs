use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use ai::provider::Completion;
use ai::{
    ChatInput, DraftQuoteInput, MessagesRequest, MessagesResponse, Mode, Provider, Usage,
    draft_quote, reconcile_statement, run_turn,
};
use config::AiSettings;
use extraction::extract;
use kernel::{AppError, AppResult};
use serde_json::Value;
use uuid::Uuid;

use crate::case::{
    Case, Expected, ExpectedStep, Kind, Refs, fill, fill_response, fill_text, fixture,
    template_response, write_case,
};
use crate::compare::{Actual, differences, verdict};
use crate::replay::{REPLAY_MODEL, ReplayProvider};
use crate::report::{CaseReport, Report};
use crate::world::{ROLE, World};

#[derive(Clone, Copy)]
pub enum Source<'a> {
    Replay,
    Live(&'a dyn Provider),
}

pub struct Plan<'a> {
    pub cases_dir: PathBuf,
    pub settings: AiSettings,
    pub source: Source<'a>,
    pub record: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub request: MessagesRequest,
    pub response: Option<MessagesResponse>,
}

pub struct Recorder<'a> {
    inner: &'a dyn Provider,
    calls: Mutex<Vec<Call>>,
}

impl<'a> Recorder<'a> {
    pub fn new(inner: &'a dyn Provider) -> Recorder<'a> {
        Recorder {
            inner,
            calls: Mutex::new(Vec::new()),
        }
    }

    pub fn calls(&self) -> Vec<Call> {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    async fn forward(&self, request: &MessagesRequest) -> AppResult<MessagesResponse> {
        let result = self.inner.complete(request).await;
        let call = Call {
            request: request.clone(),
            response: result.as_ref().ok().cloned(),
        };
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(call);
        result
    }
}

impl Provider for Recorder<'_> {
    fn mode(&self) -> Mode {
        self.inner.mode()
    }

    fn model(&self) -> &str {
        self.inner.model()
    }

    fn complete<'b>(&'b self, request: &'b MessagesRequest) -> Completion<'b> {
        Box::pin(self.forward(request))
    }
}

pub fn describe(error: &AppError) -> String {
    match error {
        AppError::Validation { fields } => {
            let found: Vec<String> = fields
                .iter()
                .map(|field| format!("{} {}", field.field, field.code))
                .collect();
            format!("validation failed: {}", found.join(", "))
        }
        other => other.to_string(),
    }
}

pub fn source_model<'a>(source: Source<'a>) -> &'a str {
    match source {
        Source::Replay => REPLAY_MODEL,
        Source::Live(provider) => provider.model(),
    }
}

enum Target {
    Inbox(Uuid),
    Message(String),
    Statement(Uuid),
    Quote(DraftQuoteInput),
}

pub fn wrong_input(case: &Case) -> AppError {
    AppError::Internal(format!(
        "case {}: the input does not fit kind {}",
        case.id,
        case.kind.as_str()
    ))
}

fn text_of(case: &Case) -> AppResult<&str> {
    case.input.text().ok_or_else(|| wrong_input(case))
}

async fn prepare(world: &mut World, dir: &Path, case: &Case) -> AppResult<Target> {
    Ok(match case.kind {
        Kind::Extraction => {
            let name = text_of(case)?;
            let bytes = fixture(dir, name)?;
            Target::Inbox(world.upload(name, bytes).await?)
        }
        Kind::Chat => Target::Message(fill_text(text_of(case)?, &world.refs)?),
        Kind::Bank => Target::Statement(world.import(&fixture(dir, text_of(case)?)?).await?),
        Kind::Quote => {
            let quote = case.input.quote().ok_or_else(|| wrong_input(case))?;
            Target::Quote(world.draft_input(quote)?)
        }
    })
}

async fn pipeline(
    world: &World,
    provider: &dyn Provider,
    settings: &AiSettings,
    target: Target,
) -> AppResult<()> {
    let (db, tenant, user) = (world.db(), world.tenant, world.user);
    match target {
        Target::Inbox(inbox_id) => {
            let caller = (world.actor(), ROLE);
            extract(db, provider, settings, tenant, caller, inbox_id).await?;
        }
        Target::Message(message) => {
            let input = ChatInput {
                message,
                document_id: None,
            };
            run_turn(db, provider, settings, user, tenant, ROLE, input).await?;
        }
        Target::Statement(statement) => {
            reconcile_statement(db, provider, settings, user, tenant, ROLE, statement).await?;
        }
        Target::Quote(input) => {
            draft_quote(db, provider, settings, user, tenant, ROLE, input).await?;
        }
    }
    Ok(())
}

fn filled_expected(expected: &Expected, refs: &Refs) -> AppResult<Expected> {
    let Expected::Steps(steps) = expected else {
        return Ok(expected.clone());
    };
    let mut filled = Vec::new();
    for step in steps {
        let subset = fill(&Value::Object(step.input_subset.clone()), refs)?;
        let Value::Object(input_subset) = subset else {
            return Err(AppError::Internal("input_subset is not an object".into()));
        };
        filled.push(ExpectedStep {
            tool: step.tool.clone(),
            input_subset,
        });
    }
    Ok(Expected::Steps(filled))
}

pub struct CaseRun {
    pub report: CaseReport,
    pub recorded: Vec<MessagesResponse>,
    pub calls: Vec<Call>,
}

fn replay_responses(
    case: &Case,
    refs: &Refs,
    source: Source<'_>,
) -> AppResult<Vec<MessagesResponse>> {
    match source {
        Source::Replay => case
            .recorded
            .iter()
            .map(|response| fill_response(response, refs))
            .collect(),
        Source::Live(_) => Ok(Vec::new()),
    }
}

async fn attempt(plan: &Plan<'_>, case: &Case, world: &mut World) -> AppResult<CaseRun> {
    let target = prepare(world, &plan.cases_dir, case).await?;
    let replay = ReplayProvider::new(&case.id, replay_responses(case, &world.refs, plan.source)?);
    let inner: &dyn Provider = match plan.source {
        Source::Replay => &replay,
        Source::Live(provider) => provider,
    };
    let recorder = Recorder::new(inner);
    let outcome = pipeline(world, &recorder, &plan.settings, target).await;
    let error = outcome.err().map(|error| describe(&error));
    let proposals = world.proposals().await?;
    let expected = filled_expected(&case.expected, &world.refs)?;
    let rationale = case.rationale_contains.as_deref();
    let mut difference = differences(&expected, rationale, &Actual::from_proposals(&proposals));
    if let (Source::Replay, Err(problem)) = (plan.source, replay.check()) {
        difference.insert(0, problem);
    }
    let calls = recorder.calls();
    let recorded = calls
        .iter()
        .filter_map(|call| call.response.as_ref())
        .map(|response| template_response(response, &world.refs))
        .collect();
    Ok(CaseRun {
        report: CaseReport::new(case, verdict(&difference), difference, error, &calls),
        recorded,
        calls,
    })
}

pub async fn run_case(plan: &Plan<'_>, case: &Case) -> CaseRun {
    let failed = |error: AppError| CaseRun {
        report: CaseReport::failed(case, describe(&error)),
        recorded: Vec::new(),
        calls: Vec::new(),
    };
    let mut world = match World::create(case).await {
        Ok(world) => world,
        Err(error) => return failed(error),
    };
    let run = attempt(plan, case, &mut world).await;
    let dropped = world.drop().await;
    match (run, dropped) {
        (Ok(run), Ok(())) => run,
        (Err(error), _) | (Ok(_), Err(error)) => failed(error),
    }
}

pub async fn run_cases(plan: &Plan<'_>, cases: &[Case]) -> AppResult<Report> {
    let mut reports = Vec::new();
    for case in cases {
        let run = run_case(plan, case).await;
        if let (Some(dir), false) = (&plan.record, run.recorded.is_empty()) {
            let recorded = Case {
                recorded: run.recorded,
                ..case.clone()
            };
            write_case(dir, &recorded)?;
        }
        reports.push(run.report);
    }
    Ok(Report::new(source_model(plan.source), reports))
}

pub fn usage_of(calls: &[Call]) -> Usage {
    let mut total = Usage::default();
    for response in calls.iter().filter_map(|call| call.response.as_ref()) {
        total.add(&response.usage);
    }
    total
}

#[cfg(test)]
mod tests {
    use kernel::{Code, FieldError};

    use super::*;

    const INVALID_A: Code = Code::new("invalid_a");
    const INVALID_B: Code = Code::new("invalid_b");

    #[test]
    fn r6_errors_are_described_with_their_fields() {
        let error = AppError::Validation {
            fields: vec![
                FieldError {
                    field: "a".into(),
                    code: INVALID_A,
                    detail: None,
                    message: "A".into(),
                },
                FieldError {
                    field: "b".into(),
                    code: INVALID_B,
                    detail: None,
                    message: "B".into(),
                },
            ],
        };
        assert_eq!(
            describe(&error),
            "validation failed: a invalid_a, b invalid_b"
        );
        assert_eq!(describe(&AppError::NotFound), "not found");
        assert_eq!(source_model(Source::Replay), "replay");
    }
}
