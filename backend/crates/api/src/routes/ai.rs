use ai::Mode;
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use kernel::AppError;
use kernel::date::BUSINESS_TZ;
use proposals::{AiMetrics, ai_metrics};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tools::{Effect, ToolSpec, tools_for};
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::extract::ApiQuery;
use crate::routes::proposals::readable;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const AI_TOOLS_PATH: &str = "/api/v1/ai/tools";
pub const AI_STATUS_PATH: &str = "/api/v1/ai/status";
pub const AI_METRICS_PATH: &str = "/api/v1/ai/metrics";

#[derive(Debug, Deserialize)]
pub struct MetricsQuery {
    from: Option<String>,
    to: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AiStatus {
    mode: Mode,
    model: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AiTool {
    name: &'static str,
    description: &'static str,
    effect: Effect,
    #[schema(value_type = Object)]
    input_schema: Value,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AiToolsBody {
    tools: Vec<AiTool>,
}

impl From<&ToolSpec> for AiTool {
    fn from(spec: &ToolSpec) -> AiTool {
        AiTool {
            name: spec.name,
            description: spec.description,
            effect: spec.effect,
            input_schema: spec.input_schema.clone(),
        }
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(AI_TOOLS_PATH, get(list_tools))
        .route(AI_STATUS_PATH, get(status))
        .route(AI_METRICS_PATH, get(metrics))
}

#[utoipa::path(
    get,
    path = AI_TOOLS_PATH,
    tag = "ai",
    responses(
        (status = 200, description = "The tools the current member may use", body = AiToolsBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_tools(current: CurrentTenant) -> Json<AiToolsBody> {
    let tools = tools_for(current.role)
        .into_iter()
        .map(AiTool::from)
        .collect();
    Json(AiToolsBody { tools })
}

#[utoipa::path(
    get,
    path = AI_STATUS_PATH,
    tag = "ai",
    responses(
        (status = 200, description = "Whether the AI runs live or in demo mode, and its model", body = AiStatus),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn status(State(state): State<AppState>, _current: CurrentTenant) -> Json<AiStatus> {
    Json(AiStatus {
        mode: state.ai.mode(),
        model: state.ai.model().to_string(),
    })
}

#[utoipa::path(
    get,
    path = AI_METRICS_PATH,
    tag = "ai",
    params(
        ("from" = Option<String>, Query, description = format!("First day, YYYY-MM-DD in {BUSINESS_TZ}; default 30 days before to")),
        ("to" = Option<String>, Query, description = format!("Day after the last day, YYYY-MM-DD in {BUSINESS_TZ}; default tomorrow")),
    ),
    responses(
        (status = 200, description = "Share of AI proposals applied without human edits, and corrections afterwards", body = AiMetrics),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn metrics(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiQuery(query): ApiQuery<MetricsQuery>,
) -> Result<Json<AiMetrics>, ApiError> {
    readable(&current)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let (from, to) = (query.from.as_deref(), query.to.as_deref());
    Ok(Json(ai_metrics(db, current.tenant, from, to).await?))
}
