use ai::{ChatInput, ChatOutcome, reconcile_statement, run_turn};
use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use kernel::AppError;
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error_response::ErrorResponse;
use crate::extract::ApiJson;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const AI_CHAT_PATH: &str = "/api/v1/ai/chat";
pub const AI_RECONCILE_PATH: &str = "/api/v1/ai/reconcile";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, ToSchema)]
pub struct ReconcileInput {
    pub statement_id: Uuid,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(AI_CHAT_PATH, post(chat))
        .route(AI_RECONCILE_PATH, post(reconcile))
}

#[utoipa::path(
    post,
    path = AI_CHAT_PATH,
    tag = "ai",
    request_body = ChatInput,
    responses(
        (status = 200, description = "The assistant's reply and the proposal it recorded", body = ChatOutcome),
        (status = 429, description = "ai_budget_exhausted: the organization used its AI budget for today", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn chat(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiJson(input): ApiJson<ChatInput>,
) -> Result<Json<ChatOutcome>, ApiError> {
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let outcome = run_turn(
        db,
        state.ai.as_ref(),
        &state.ai_settings,
        current.user_id,
        current.tenant,
        current.role,
        input,
    )
    .await?;
    Ok(Json(outcome))
}

#[utoipa::path(
    post,
    path = AI_RECONCILE_PATH,
    tag = "ai",
    request_body = ReconcileInput,
    responses(
        (status = 200, description = "The assistant's reconciliation reply and the proposal it recorded", body = ChatOutcome),
        (status = 429, description = "ai_budget_exhausted: the organization used its AI budget for today", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn reconcile(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiJson(input): ApiJson<ReconcileInput>,
) -> Result<Json<ChatOutcome>, ApiError> {
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let outcome = reconcile_statement(
        db,
        state.ai.as_ref(),
        &state.ai_settings,
        current.user_id,
        current.tenant,
        current.role,
        input.statement_id,
    )
    .await?;
    Ok(Json(outcome))
}
