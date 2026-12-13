use axum::extract::State;
use axum::routing::put;
use axum::{Json, Router};
use commands::execute;
use kernel::{Actor, ActorKind, AppError};
use org::{SetUserLocale, UserLocale};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::extract::ApiJson;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const ACCOUNT_LOCALE_PATH: &str = "/api/v1/account/locale";

#[derive(Debug, Deserialize, ToSchema)]
pub struct LocaleBody {
    pub(crate) locale: String,
}

pub fn router() -> Router<AppState> {
    Router::new().route(ACCOUNT_LOCALE_PATH, put(set_locale))
}

#[utoipa::path(
    put,
    path = ACCOUNT_LOCALE_PATH,
    tag = "account",
    request_body = LocaleBody,
    responses(
        (status = 200, description = "Language changed", body = UserLocale),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn set_locale(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiJson(body): ApiJson<LocaleBody>,
) -> Result<Json<UserLocale>, ApiError> {
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    let command = SetUserLocale {
        locale: body.locale,
    };
    let output = execute(db, actor, current.tenant, current.role, command).await?;
    Ok(Json(output))
}
