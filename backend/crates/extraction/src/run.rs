use ai::usage::{UsageRecord, record_usage};
use ai::{Mode, Provider, Usage};
use commands::{AuditRecord, AuditTrail, Outcome, execute, record_with};
use config::AiSettings;
use db::{Db, DbError};
use inbox::DocumentFields;
use inbox::record::{RECORD_COMMAND, not_pending};
use inbox::store::PENDING_EXTRACTION;
use kernel::Code;
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole, TenantId};
use proposals::commands::OPEN;
use proposals::model::Origin;
use proposals::{CreateProposal, Proposal, ProposalStepInput};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::parse::{Parsed, parse};
use crate::prompt::{file_block, request};

pub const EXTRACT_COMMAND: &str = "inbox.extract";
pub const EXTRACTION_OPEN: Code = Code::new("inbox_extraction_open");
pub const UNAVAILABLE: Code = Code::new("ai_extraction_unavailable");
pub const FAILED: Code = Code::new("inbox_extraction_failed");
pub const ALL_PASSED: &str = "All checks passed";
pub const PROPOSED: &str = "proposed";

pub type Caller = (Actor, MembershipRole);

pub fn extraction_open() -> AppError {
    AppError::Conflict {
        code: EXTRACTION_OPEN,
        message: "An open proposal already records the fields of this document".into(),
    }
}

pub fn unavailable() -> AppError {
    AppError::Conflict {
        code: UNAVAILABLE,
        message: "AI extraction needs a live AI provider".into(),
    }
}

pub fn failed(reasons: &[(String, String)]) -> AppError {
    let named: Vec<String> = reasons
        .iter()
        .map(|(model, reason)| format!("{model}: {reason}"))
        .collect();
    AppError::Unprocessable {
        code: FAILED,
        message: format!("The document could not be read: {}", named.join("; ")),
    }
}

pub fn rationale(failures: &[Code]) -> String {
    if failures.is_empty() {
        ALL_PASSED.to_string()
    } else {
        let names: Vec<&str> = failures.iter().map(|code| code.as_str()).collect();
        format!("Failed checks: {}", names.join(", "))
    }
}

type FileRow = (String, Option<Vec<u8>>, Option<String>);

const FILE_SQL: &str = "SELECT status, file, content_type FROM inbox_documents WHERE id = $1";

async fn pending_file(db: &Db, tenant: TenantId, inbox_id: Uuid) -> AppResult<Value> {
    let mut tx = db.tenant_tx(tenant).await?;
    let found: Option<FileRow> = sqlx::query_as(FILE_SQL)
        .bind(inbox_id)
        .fetch_optional(tx.conn())
        .await
        .map_err(DbError::from)?;
    let open_sql = format!(
        "SELECT EXISTS (SELECT 1 FROM ai_proposals WHERE {OPEN} AND id IN \
         (SELECT proposal_id FROM ai_proposal_steps WHERE tool = $1 AND input->>'inbox_id' = $2))"
    );
    let open: bool = sqlx::query_scalar(&open_sql)
        .bind(RECORD_COMMAND)
        .bind(inbox_id.to_string())
        .fetch_one(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    let (status, file, content_type) = found.ok_or(AppError::NotFound)?;
    let (Some(file), Some(content_type)) = (file, content_type) else {
        return Err(not_pending());
    };
    if status != PENDING_EXTRACTION {
        return Err(not_pending());
    }
    if open {
        return Err(extraction_open());
    }
    file_block(&content_type, &file)
}

struct Chosen {
    model: String,
    usage_id: Uuid,
    fields: Box<DocumentFields>,
    failures: Vec<Code>,
}

type Attempt = Result<Chosen, (String, String)>;

struct Run<'a> {
    db: &'a Db,
    provider: &'a dyn Provider,
    settings: &'a AiSettings,
    tenant: TenantId,
    caller: Caller,
    file: Value,
    models: Vec<String>,
}

impl Run<'_> {
    async fn call(&mut self, model: &str) -> AppResult<Attempt> {
        let budget = self.settings.daily_token_budget;
        ai::budget::check(self.db, self.tenant, budget, 0).await?;
        self.models.push(model.to_string());
        let request = request(model, self.settings.max_tokens, self.file.clone());
        let response = self.provider.complete(&request).await;
        let (rounds, usage) = match &response {
            Ok(response) => (1, response.usage),
            Err(_) => (0, Usage::default()),
        };
        let record = UsageRecord {
            tenant: self.tenant,
            user: self.caller.0.user_id,
            mode: self.provider.mode(),
            model,
            rounds,
            usage,
        };
        let usage_id = record_usage(self.db, &record).await?;
        let model = model.to_string();
        Ok(match parse(&response?.content) {
            Parsed::Valid { fields, failures } => Ok(Chosen {
                model,
                usage_id,
                fields,
                failures,
            }),
            Parsed::Invalid(reason) => Err((model, reason)),
        })
    }

    async fn choose(&mut self) -> AppResult<Chosen> {
        let small_model = self.settings.extract_model_small.clone();
        let small = match self.call(&small_model).await? {
            Ok(chosen) if chosen.failures.is_empty() => return Ok(chosen),
            other => other,
        };
        let large_model = self.settings.extract_model_large.clone();
        match (small, self.call(&large_model).await?) {
            (_, Ok(chosen)) | (Ok(chosen), Err(_)) => Ok(chosen),
            (Err(first), Err(second)) => Err(failed(&[first, second])),
        }
    }

    async fn propose(&self, inbox_id: Uuid, chosen: Chosen) -> AppResult<Proposal> {
        let Chosen {
            model,
            usage_id,
            fields,
            failures,
        } = chosen;
        let command = CreateProposal {
            summary: format!("Fields for {} from {}", fields.number, fields.supplier_name),
            steps: vec![ProposalStepInput {
                tool: RECORD_COMMAND.to_string(),
                input: json!({ "inbox_id": inbox_id, "fields": fields }),
            }],
            rationale: Some(rationale(&failures)),
            origin: Origin::Extraction,
            untrusted: true,
            model: Some(model),
            usage_id: Some(usage_id),
        };
        let (actor, role) = self.caller;
        let ai = Actor {
            user_id: actor.user_id,
            kind: ActorKind::Ai,
        };
        execute(self.db, ai, self.tenant, role, command).await
    }

    async fn audit(&self, inbox_id: Uuid, result: &AppResult<Proposal>) -> AppResult<()> {
        let (outcome, error_code, proposal_id) = match result {
            Ok(proposal) => (Outcome::Ok, None, Some(proposal.id)),
            Err(error) => (Outcome::Error, Some(error.code().as_str()), None),
        };
        let input = json!({
            "inbox_id": inbox_id,
            "models": self.models,
            "outcome": error_code.unwrap_or(PROPOSED),
        });
        let entry = AuditRecord {
            tenant: self.tenant,
            actor: self.caller.0,
            command: EXTRACT_COMMAND,
            outcome,
            error_code,
            input: &input,
        };
        let trail = AuditTrail {
            proposal_id,
            ai_model: result.as_ref().ok().and_then(|p| p.model.clone()),
            ..AuditTrail::default()
        };
        let mut tx = self.db.tenant_tx(self.tenant).await?;
        record_with(tx.conn(), &entry, &trail).await?;
        tx.commit().await?;
        Ok(())
    }
}

pub async fn extract(
    db: &Db,
    provider: &dyn Provider,
    settings: &AiSettings,
    tenant: TenantId,
    caller: Caller,
    inbox_id: Uuid,
) -> AppResult<Proposal> {
    let file = pending_file(db, tenant, inbox_id).await?;
    if provider.mode() != Mode::Live {
        return Err(unavailable());
    }
    let mut run = Run {
        db,
        provider,
        settings,
        tenant,
        caller,
        file,
        models: Vec::new(),
    };
    let result = match run.choose().await {
        Ok(chosen) => run.propose(inbox_id, chosen).await,
        Err(error) => Err(error),
    };
    run.audit(inbox_id, &result).await?;
    result
}
