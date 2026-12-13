use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use commands::{AuditTrail, execute};
use kernel::{Actor, ActorKind, AppError, Permission};
use reminders::{
    DismissReminder, PolicyInput, ReminderPolicy, ReminderQuery, ReminderView, SendReminder,
    SentReminder, UpdatePolicy, document_reminders, get_policy, list_reminders, send_reminder,
};

use crate::error_response::ErrorResponse;
use crate::extract::{ApiJson, ApiPath, ApiQuery};
use crate::routes::einvoice::allowed;
use crate::routes::members::path_id;
use crate::session::extract::require_fresh;
use crate::session::{CurrentSession, CurrentTenant};
use crate::{ApiError, AppState};

pub const POLICY_PATH: &str = "/api/v1/reminders/policy";
pub const REMINDERS_PATH: &str = "/api/v1/reminders";
pub const SEND_PATH: &str = "/api/v1/reminders/{id}/send";
pub const DISMISS_PATH: &str = "/api/v1/reminders/{id}/dismiss";
pub const DOCUMENT_REMINDERS_PATH: &str = "/api/v1/documents/{id}/reminders";

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            POLICY_PATH,
            get(reminder_policy).put(update_reminder_policy),
        )
        .route(REMINDERS_PATH, get(list_payment_reminders))
        .route(SEND_PATH, post(send_payment_reminder))
        .route(DISMISS_PATH, post(dismiss_payment_reminder))
        .route(DOCUMENT_REMINDERS_PATH, get(list_document_reminders))
}

fn human(current: &CurrentTenant) -> Actor {
    Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    }
}

#[utoipa::path(
    get,
    path = POLICY_PATH,
    tag = "reminders",
    responses(
        (status = 200, description = "The payment reminder policy, created with the defaults on first read", body = ReminderPolicy),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn reminder_policy(
    State(state): State<AppState>,
    current: CurrentTenant,
) -> Result<Json<ReminderPolicy>, ApiError> {
    allowed(current.role, Permission::DocumentsRead)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    Ok(Json(get_policy(db, current.tenant).await?))
}

#[utoipa::path(
    put,
    path = POLICY_PATH,
    tag = "reminders",
    request_body = PolicyInput,
    responses(
        (status = 200, description = "The updated payment reminder policy", body = ReminderPolicy),
        (status = 403, description = "Forbidden; reauth_required when turning auto_send on more than 10 minutes after the last sign-in or re-authentication", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn update_reminder_policy(
    State(state): State<AppState>,
    session: CurrentSession,
    current: CurrentTenant,
    ApiJson(input): ApiJson<PolicyInput>,
) -> Result<Json<ReminderPolicy>, ApiError> {
    let recent_auth = require_fresh(&session.info).is_ok();
    let command = UpdatePolicy { input, recent_auth };
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let actor = human(&current);
    let policy = execute(db, actor, current.tenant, current.role, command).await?;
    Ok(Json(policy))
}

#[utoipa::path(
    get,
    path = REMINDERS_PATH,
    tag = "reminders",
    params(
        ("status" = Option<String>, Query, description = "Only reminders with this status: pending, sent, dismissed or cancelled"),
    ),
    responses(
        (status = 200, description = "Payment reminders, newest first", body = Vec<ReminderView>),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_payment_reminders(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiQuery(query): ApiQuery<ReminderQuery>,
) -> Result<Json<Vec<ReminderView>>, ApiError> {
    allowed(current.role, Permission::DocumentsRead)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    Ok(Json(list_reminders(db, current.tenant, query).await?))
}

#[utoipa::path(
    post,
    path = SEND_PATH,
    tag = "reminders",
    params(
        ("id" = Uuid, Path, description = "Pending reminder id"),
        ("idempotency-key" = Option<String>, Header, description = "Replays the first response for a repeated key"),
    ),
    responses(
        (status = 200, description = "The sent reminder and its queued email, without the body and attachment bytes", body = SentReminder),
        (status = 409, description = "reminder_not_pending, reminder_obsolete or reminder_no_recipient", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn send_payment_reminder(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<SentReminder>, ApiError> {
    let input = SendReminder {
        reminder_id: path_id(&id)?,
    };
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let who = (human(&current), current.tenant, current.role);
    let sent = send_reminder(db, who, AuditTrail::default(), input, false).await?;
    Ok(Json(sent))
}

#[utoipa::path(
    post,
    path = DISMISS_PATH,
    tag = "reminders",
    params(("id" = Uuid, Path, description = "Pending reminder id")),
    responses(
        (status = 200, description = "The dismissed reminder", body = ReminderView),
        (status = 409, description = "reminder_not_pending", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn dismiss_payment_reminder(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<ReminderView>, ApiError> {
    let command = DismissReminder {
        reminder_id: path_id(&id)?,
    };
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let actor = human(&current);
    let view = execute(db, actor, current.tenant, current.role, command).await?;
    Ok(Json(view))
}

#[utoipa::path(
    get,
    path = DOCUMENT_REMINDERS_PATH,
    tag = "documents",
    params(("id" = Uuid, Path, description = "Invoice id")),
    responses(
        (status = 200, description = "The payment reminders of the invoice, newest first", body = Vec<ReminderView>),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_document_reminders(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Vec<ReminderView>>, ApiError> {
    let id = path_id(&id)?;
    allowed(current.role, Permission::DocumentsRead)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    Ok(Json(document_reminders(db, current.tenant, id).await?))
}
