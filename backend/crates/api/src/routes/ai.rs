use ai::Mode;
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use serde_json::Value;
use tools::{Effect, ToolSpec, tools_for};
use utoipa::ToSchema;

use crate::AppState;
use crate::error_response::ErrorResponse;
use crate::session::CurrentTenant;

pub const AI_TOOLS_PATH: &str = "/api/v1/ai/tools";
pub const AI_STATUS_PATH: &str = "/api/v1/ai/status";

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
