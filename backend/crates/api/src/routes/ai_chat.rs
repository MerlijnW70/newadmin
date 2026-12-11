use ai::{ChatInput, ChatOutcome, run_turn};
use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use kernel::AppError;

use crate::error_response::ErrorResponse;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const AI_CHAT_PATH: &str = "/api/v1/ai/chat";

pub fn router() -> Router<AppState> {
    Router::new().route(AI_CHAT_PATH, post(chat))
}

#[utoipa::path(
    post,
    path = AI_CHAT_PATH,
    tag = "ai",
    request_body = ChatInput,
    responses(
        (status = 200, description = "The assistant's reply and the proposal it recorded", body = ChatOutcome),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn chat(
    State(state): State<AppState>,
    current: CurrentTenant,
    Json(input): Json<ChatInput>,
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
