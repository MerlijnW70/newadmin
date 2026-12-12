use db::{Db, DbError};
use kernel::Code;
use kernel::{AppError, AppResult, FieldError, TenantId};
use numbering::Kind;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::batch::ImportSource;

pub const TOTALS_MISMATCH: Code = Code::new("totals_mismatch");
pub const DROPPED_INVALID: Code = Code::new("dropped_invalid");
pub const MAX_RUNS: i64 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Create,
    Link,
    AlreadyImported,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecordKind {
    Client,
    Document,
}

impl RecordKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RecordKind::Client => "client",
            RecordKind::Document => "document",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MatchField {
    VatNumber,
    CocNumber,
    Email,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ClientPlan {
    pub external_id: String,
    pub action: Action,
    pub target_id: Option<Uuid>,
    pub matched_on: Option<MatchField>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DocumentPlan {
    pub external_id: String,
    pub kind: Kind,
    pub number: String,
    pub action: Action,
    pub target_id: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ImportError {
    pub record_kind: RecordKind,
    pub external_id: String,
    pub field: String,
    pub code: String,
}

impl ImportError {
    pub fn new(record_kind: RecordKind, external_id: &str, field: &str, code: Code) -> Self {
        ImportError {
            record_kind,
            external_id: external_id.into(),
            field: field.into(),
            code: code.to_string(),
        }
    }

    pub fn from_fields(record_kind: RecordKind, external_id: &str, error: AppError) -> Vec<Self> {
        let fields = match error {
            AppError::Validation { fields } => fields,
            other => vec![FieldError {
                field: String::new(),
                code: other.code(),
                detail: None,
                message: other.to_string(),
            }],
        };
        fields
            .into_iter()
            .map(|field| ImportError {
                record_kind,
                external_id: external_id.into(),
                code: field.wire_code(),
                field: field.field,
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ImportWarning {
    pub code: String,
    pub external_id: String,
    pub field: String,
    pub ours: String,
    pub theirs: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CounterRaise {
    pub kind: Kind,
    pub period: String,
    pub next: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ActionCounts {
    pub create: usize,
    pub link: usize,
    pub already_imported: usize,
    pub error: usize,
}

impl ActionCounts {
    pub fn of(actions: impl Iterator<Item = Action>) -> ActionCounts {
        let mut counts = ActionCounts::default();
        for action in actions {
            let slot = match action {
                Action::Create => &mut counts.create,
                Action::Link => &mut counts.link,
                Action::AlreadyImported => &mut counts.already_imported,
                Action::Error => &mut counts.error,
            };
            *slot += 1;
        }
        counts
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ImportCounts {
    pub clients: ActionCounts,
    pub documents: ActionCounts,
}

impl ImportCounts {
    pub fn has_errors(&self) -> bool {
        self.clients.error + self.documents.error > 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ImportReport {
    pub source: ImportSource,
    pub clients: Vec<ClientPlan>,
    pub documents: Vec<DocumentPlan>,
    pub errors: Vec<ImportError>,
    pub warnings: Vec<ImportWarning>,
    pub counters: Vec<CounterRaise>,
    pub counts: ImportCounts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ImportResult {
    pub run_id: Uuid,
    pub report: ImportReport,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ImportRun {
    pub id: Uuid,
    pub source: ImportSource,
    #[schema(format = DateTime)]
    pub created_at: String,
    pub summary: ImportCounts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ImportRuns {
    pub runs: Vec<ImportRun>,
}

fn decode<T: serde::de::DeserializeOwned>(value: Value) -> AppResult<T> {
    serde_json::from_value(value).map_err(|error| AppError::Internal(error.to_string()))
}

pub async fn list_runs(db: &Db, tenant: TenantId) -> AppResult<ImportRuns> {
    let mut tx = db.tenant_tx(tenant).await?;
    let rows: Vec<(Uuid, Value, String, Value)> = sqlx::query_as(
        "SELECT id, to_jsonb(source), \
         to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), \
         report->'counts' FROM import_runs ORDER BY created_at DESC, id DESC LIMIT $1",
    )
    .bind(MAX_RUNS)
    .fetch_all(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    let runs = rows
        .into_iter()
        .map(|(id, source, created_at, counts)| {
            Ok(ImportRun {
                id,
                source: decode(source)?,
                created_at,
                summary: decode(counts)?,
            })
        })
        .collect::<AppResult<Vec<_>>>()?;
    Ok(ImportRuns { runs })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kernel::codes::{INVALID_VAT_NUMBER, NOT_FOUND};
    use serde_json::json;

    #[test]
    fn counts_tally_each_action() {
        let actions = [
            Action::Create,
            Action::Create,
            Action::Link,
            Action::AlreadyImported,
            Action::Error,
            Action::Create,
        ];
        let counts = ActionCounts::of(actions.into_iter());
        let expected = ActionCounts {
            create: 3,
            link: 1,
            already_imported: 1,
            error: 1,
        };
        assert_eq!(counts, expected);
        let clean = ImportCounts {
            clients: ActionCounts::of([Action::Create, Action::Link].into_iter()),
            documents: ActionCounts::of([Action::AlreadyImported].into_iter()),
        };
        assert!(!clean.has_errors());
        for (clients, documents) in [(1, 0), (0, 1)] {
            let mut counts = clean;
            counts.clients.error = clients;
            counts.documents.error = documents;
            assert!(counts.has_errors());
        }
    }

    #[test]
    fn names_serialize_in_snake_case() {
        assert_eq!(json!(Action::AlreadyImported), json!("already_imported"));
        assert_eq!(json!(Action::Link), json!("link"));
        assert_eq!(json!(MatchField::VatNumber), json!("vat_number"));
        assert_eq!(json!(MatchField::CocNumber), json!("coc_number"));
        assert_eq!(json!(RecordKind::Document), json!("document"));
        assert_eq!(RecordKind::Client.as_str(), "client");
        assert_eq!(RecordKind::Document.as_str(), "document");
        assert_eq!(
            (TOTALS_MISMATCH.as_str(), MAX_RUNS),
            ("totals_mismatch", 50)
        );
    }

    #[test]
    fn validation_errors_become_record_errors() {
        let error = AppError::Validation {
            fields: vec![FieldError {
                field: "vat_number".into(),
                code: INVALID_VAT_NUMBER,
                detail: None,
                message: "m".into(),
            }],
        };
        let found = ImportError::from_fields(RecordKind::Client, "c1", error);
        let expected = ImportError::new(RecordKind::Client, "c1", "vat_number", INVALID_VAT_NUMBER);
        assert_eq!(found, vec![expected]);
        let detailed = AppError::Validation {
            fields: vec![FieldError {
                field: "file".into(),
                code: INVALID_VAT_NUMBER,
                detail: Some("BTW"),
                message: "m".into(),
            }],
        };
        let found = ImportError::from_fields(RecordKind::Client, "c2", detailed);
        assert_eq!(found[0].code, "invalid_vat_number:BTW");
        assert_eq!(
            (found[0].field.as_str(), found[0].external_id.as_str()),
            ("file", "c2")
        );
        let found = ImportError::from_fields(RecordKind::Document, "d1", AppError::NotFound);
        assert_eq!(
            found,
            vec![ImportError::new(RecordKind::Document, "d1", "", NOT_FOUND)]
        );
    }
}
