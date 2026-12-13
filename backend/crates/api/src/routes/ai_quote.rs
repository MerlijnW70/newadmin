use ai::{ChatOutcome, DraftQuoteInput, PriceCheck, draft_quote, price_check};
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use kernel::AppError;

use crate::error_response::ErrorResponse;
use crate::extract::{ApiJson, ApiPath};
use crate::routes::members::path_id;
use crate::routes::proposals::readable;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const AI_DRAFT_QUOTE_PATH: &str = "/api/v1/ai/draft-quote";
pub const PRICE_CHECK_PATH: &str = "/api/v1/proposals/{id}/price-check";

pub fn router() -> Router<AppState> {
    Router::new()
        .route(AI_DRAFT_QUOTE_PATH, post(draft))
        .route(PRICE_CHECK_PATH, get(check))
}

#[utoipa::path(
    post,
    path = AI_DRAFT_QUOTE_PATH,
    tag = "ai",
    request_body = DraftQuoteInput,
    responses(
        (status = 200, description = "The assistant's reply and the draft quote it proposed", body = ChatOutcome),
        (status = 429, description = "ai_budget_exhausted: the organization used its AI budget for today", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn draft(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiJson(input): ApiJson<DraftQuoteInput>,
) -> Result<Json<ChatOutcome>, ApiError> {
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let outcome = draft_quote(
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
    get,
    path = PRICE_CHECK_PATH,
    tag = "ai",
    params(("id" = Uuid, Path, description = "Proposal id")),
    responses(
        (status = 200, description = "For every proposed line, whether its price was charged before", body = PriceCheck),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn check(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<PriceCheck>, ApiError> {
    let id = path_id(&id)?;
    readable(&current)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    Ok(Json(price_check(db, current.tenant, id).await?))
}
