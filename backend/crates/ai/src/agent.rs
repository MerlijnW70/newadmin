use commands::execute;
use config::AiSettings;
use db::clock::today;
use db::{Db, DbError};
use documents::get_document;
use kernel::codes::INVALID_LENGTH;
use kernel::{Actor, ActorKind, AppError, AppResult, FieldError, Locale, MembershipRole};
use kernel::{TenantId, UserId};
use proposals::apply::logged_message;
use proposals::commands::MAX_RATIONALE_CHARS;
use proposals::model::Origin;
use proposals::{CreateProposal, Proposal, ProposalStepInput, settle};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tools::{Effect, dispatch, registry, tools_for};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::budget::check;
use crate::names::{from_api, to_api};
use crate::prompt::{PromptContext, system_prompt};
use crate::provider::{Message, MessagesRequest, Mode, Provider, ToolDef, Usage};
use crate::usage::{UsageRecord, record_usage};

pub const MAX_ROUNDS: u32 = 8;
pub const MAX_MESSAGE_CHARS: usize = 4000;
pub const MAX_SUMMARY_CHARS: usize = 500;
pub const DEFAULT_SUMMARY: &str = "AI proposal";
pub use tools::dispatch::UNKNOWN_TOOL;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ChatInput {
    pub message: String,
    pub document_id: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct ChatOutcome {
    pub mode: Mode,
    pub model: String,
    pub reply: String,
    pub proposal: Option<Proposal>,
    pub proposal_error: Option<String>,
    pub rounds: u32,
    pub limit_reached: bool,
    pub usage: Usage,
}

struct Turn<'a> {
    db: &'a Db,
    actor: Actor,
    tenant: TenantId,
    role: MembershipRole,
    steps: Vec<ProposalStepInput>,
    tainted: bool,
}

fn validate_message(message: &str) -> AppResult<String> {
    let message = message.trim();
    if (1..=MAX_MESSAGE_CHARS).contains(&message.chars().count()) {
        return Ok(message.to_string());
    }
    Err(AppError::Validation {
        fields: vec![FieldError {
            field: "message".into(),
            code: INVALID_LENGTH,
            detail: None,
            message: "Message must be 1 to 4000 characters".into(),
        }],
    })
}

async fn load_context(
    db: &Db,
    user: UserId,
    tenant: TenantId,
    document_id: Option<Uuid>,
) -> AppResult<PromptContext> {
    let mut tx = db.tenant_tx(tenant).await?;
    let (organization, locale): (String, String) = sqlx::query_as(
        "SELECT o.name, COALESCE(u.locale, o.default_locale) \
         FROM organizations o LEFT JOIN users u ON u.id = $2 WHERE o.id = $1",
    )
    .bind(tenant.as_uuid())
    .bind(user.as_uuid())
    .fetch_one(tx.conn())
    .await
    .map_err(DbError::from)?;
    let date = today(tx.conn()).await?.to_string();
    tx.commit().await?;
    let document = match document_id {
        Some(id) => Some(serde_json::to_value(get_document(db, tenant, id).await?)),
        None => None,
    };
    Ok(PromptContext {
        organization,
        date,
        locale: Locale::parse_field(&locale, "locale")?,
        document: document
            .transpose()
            .map_err(|error| AppError::Internal(error.to_string()))?,
    })
}

pub fn tool_defs(role: MembershipRole) -> Vec<ToolDef> {
    tools_for(role)
        .into_iter()
        .map(|spec| ToolDef {
            name: to_api(spec.name),
            description: spec.description.to_string(),
            input_schema: spec.input_schema.clone(),
        })
        .collect()
}

fn error_text(error: &AppError) -> String {
    format!("{}: {}", error.code(), logged_message(error))
}

fn tool_result(id: &Value, content: String, is_error: bool) -> Value {
    json!({ "type": "tool_result", "tool_use_id": id, "content": content, "is_error": is_error })
}

pub fn step_note(step: usize) -> String {
    format!(
        "Recorded as step {step} of the proposal. It runs only after the user approves. \
         Its output is not available now; reference it as {{\"$step\": {step}, \"$pointer\": \"/id\"}}."
    )
}

impl Turn<'_> {
    async fn answer(&mut self, block: &Value) -> Value {
        let id = &block["id"];
        let input = block["input"].clone();
        let Some(name) = block["name"].as_str().and_then(from_api) else {
            return tool_result(id, UNKNOWN_TOOL.to_string(), true);
        };
        let spec = registry().iter().find(|spec| spec.name == name);
        if spec.map(|spec| spec.effect) == Some(Effect::Write) {
            let step = self.steps.len();
            self.steps.push(ProposalStepInput {
                tool: name.to_string(),
                input,
            });
            return tool_result(id, step_note(step), false);
        }
        self.tainted |= spec.is_some_and(|spec| spec.third_party_text);
        match dispatch(self.db, self.actor, self.tenant, self.role, name, input).await {
            Ok(output) => tool_result(id, output.to_string(), false),
            Err(error) => tool_result(id, error_text(&error), true),
        }
    }

    async fn propose(
        &self,
        reply: &str,
        (model, usage_id): (&str, Uuid),
    ) -> AppResult<(Option<Proposal>, Option<String>)> {
        if self.steps.is_empty() {
            return Ok((None, None));
        }
        let text = reply.trim();
        let summary = if text.is_empty() {
            DEFAULT_SUMMARY.to_string()
        } else {
            text.chars().take(MAX_SUMMARY_CHARS).collect()
        };
        let command = CreateProposal {
            summary,
            steps: self.steps.clone(),
            rationale: Some(text.chars().take(MAX_RATIONALE_CHARS).collect()),
            origin: Origin::Chat,
            model: Some(model.to_string()),
            usage_id: Some(usage_id),
            untrusted: self.tainted,
        };
        match execute(self.db, self.actor, self.tenant, self.role, command).await {
            Ok(proposal) => {
                let user = self.actor.user_id;
                let settled = settle(self.db, user, self.tenant, self.role, proposal.id).await?;
                Ok((Some(settled), None))
            }
            Err(error @ (AppError::Validation { .. } | AppError::Denied { .. })) => {
                Ok((None, Some(error.code().to_string())))
            }
            Err(error) => Err(error),
        }
    }
}

fn reply_of(content: &[Value]) -> String {
    let texts: Vec<&str> = content
        .iter()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .collect();
    texts.join("\n\n")
}

pub async fn run_turn(
    db: &Db,
    provider: &dyn Provider,
    settings: &AiSettings,
    user: UserId,
    tenant: TenantId,
    role: MembershipRole,
    input: ChatInput,
) -> AppResult<ChatOutcome> {
    let input = ChatInput {
        message: validate_message(&input.message)?,
        document_id: input.document_id,
    };
    run_checked(db, provider, settings, user, tenant, role, input).await
}

pub async fn run_checked(
    db: &Db,
    provider: &dyn Provider,
    settings: &AiSettings,
    user: UserId,
    tenant: TenantId,
    role: MembershipRole,
    input: ChatInput,
) -> AppResult<ChatOutcome> {
    let message = input.message;
    let context = load_context(db, user, tenant, input.document_id).await?;
    let mut request = MessagesRequest {
        model: provider.model().to_string(),
        max_tokens: settings.max_tokens,
        system: system_prompt(&context),
        messages: vec![Message {
            role: "user".into(),
            content: vec![json!({ "type": "text", "text": message })],
        }],
        tools: tool_defs(role),
    };
    let mut turn = Turn {
        db,
        actor: Actor {
            user_id: user,
            kind: ActorKind::Ai,
        },
        tenant,
        role,
        steps: Vec::new(),
        tainted: false,
    };
    let mut usage = Usage::default();
    let mut rounds = 0;
    let mut limit_reached = false;
    let mut failure = None;
    let mut last = Vec::new();
    while rounds < MAX_ROUNDS {
        let used = usage.input_tokens.saturating_add(usage.output_tokens);
        if let Err(error) = check(db, tenant, settings.daily_token_budget, used).await {
            if rounds == 0 {
                return Err(error);
            }
            failure = Some(error);
            break;
        }
        let response = match provider.complete(&request).await {
            Ok(response) => response,
            Err(error) => {
                failure = Some(error);
                break;
            }
        };
        rounds += 1;
        usage.add(&response.usage);
        last = response.content.clone();
        request.messages.push(Message {
            role: "assistant".into(),
            content: response.content.clone(),
        });
        if response.stop_reason != "tool_use" {
            break;
        }
        let mut results = Vec::new();
        for block in response.content.iter().filter(|b| b["type"] == "tool_use") {
            results.push(turn.answer(block).await);
        }
        request.messages.push(Message {
            role: "user".into(),
            content: results,
        });
        limit_reached = rounds == MAX_ROUNDS;
    }
    let record = UsageRecord {
        tenant,
        user,
        mode: provider.mode(),
        model: provider.model(),
        rounds,
        usage,
    };
    let usage_id = record_usage(db, &record).await?;
    if let Some(error) = failure {
        return Err(error);
    }
    let reply = reply_of(&last);
    let provenance = (provider.model(), usage_id);
    let (proposal, proposal_error) = turn.propose(&reply, provenance).await?;
    Ok(ChatOutcome {
        mode: provider.mode(),
        model: provider.model().to_string(),
        reply,
        proposal,
        proposal_error,
        rounds,
        limit_reached,
        usage,
    })
}
