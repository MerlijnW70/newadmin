use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use commands::{Command, PERMISSION_DENIED, execute};
use db::Db;
use kernel::{Actor, ActorKind, AppError, Permission, role_allows};
use payments::{
    DocumentPayments, Payment, ReceivablesPage, ReceivablesQuery, RecordPayment, VoidPayment,
};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::extract::{ApiJson, ApiPath, ApiQuery};
use crate::routes::members::path_id;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const PAYMENTS_PATH: &str = "/api/v1/documents/{id}/payments";
pub const VOID_PATH: &str = "/api/v1/payments/{id}/void";
pub const RECEIVABLES_PATH: &str = "/api/v1/receivables";

#[derive(Debug, Deserialize, ToSchema)]
pub struct PaymentBody {
    amount: String,
    #[schema(format = Date)]
    paid_on: String,
    method: String,
    reference: Option<String>,
    note: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct VoidBody {
    reason: String,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(PAYMENTS_PATH, get(list_payments).post(record_payment))
        .route(VOID_PATH, post(void_payment))
        .route(RECEIVABLES_PATH, get(list_receivables))
}

fn db_of(state: &AppState) -> Result<&Db, AppError> {
    state.db.as_ref().ok_or(AppError::Unavailable)
}

fn readable(current: &CurrentTenant) -> Result<(), AppError> {
    if role_allows(current.role, Permission::DocumentsRead) {
        Ok(())
    } else {
        Err(AppError::Denied {
            code: PERMISSION_DENIED,
        })
    }
}

async fn run<C: Command>(
    state: &AppState,
    current: CurrentTenant,
    command: C,
) -> Result<C::Output, ApiError> {
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    let db = db_of(state)?;
    Ok(execute(db, actor, current.tenant, current.role, command).await?)
}

#[utoipa::path(
    post,
    path = PAYMENTS_PATH,
    tag = "payments",
    params(("id" = Uuid, Path, description = "Invoice id")),
    request_body = PaymentBody,
    responses(
        (status = 201, description = "Payment recorded", body = Payment),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn record_payment(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<PaymentBody>,
) -> Result<(StatusCode, Json<Payment>), ApiError> {
    let command = RecordPayment {
        document_id: path_id(&id)?,
        amount: body.amount,
        paid_on: body.paid_on,
        method: body.method,
        reference: body.reference,
        note: body.note,
    };
    let payment = run(&state, current, command).await?;
    Ok((StatusCode::CREATED, Json(payment)))
}

#[utoipa::path(
    get,
    path = PAYMENTS_PATH,
    tag = "payments",
    params(("id" = Uuid, Path, description = "Invoice id")),
    responses(
        (status = 200, description = "Payments, oldest first, with the payment summary", body = DocumentPayments),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_payments(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<DocumentPayments>, ApiError> {
    let id = path_id(&id)?;
    readable(&current)?;
    let found = payments::document_payments(db_of(&state)?, current.tenant, id).await?;
    Ok(Json(found))
}

#[utoipa::path(
    post,
    path = VOID_PATH,
    tag = "payments",
    params(("id" = Uuid, Path, description = "Payment id")),
    request_body = VoidBody,
    responses(
        (status = 200, description = "Payment voided", body = Payment),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn void_payment(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<VoidBody>,
) -> Result<Json<Payment>, ApiError> {
    let command = VoidPayment {
        id: path_id(&id)?,
        reason: body.reason,
    };
    Ok(Json(run(&state, current, command).await?))
}

#[utoipa::path(
    get,
    path = RECEIVABLES_PATH,
    tag = "payments",
    params(
        ("status" = Option<String>, Query, description = "unsettled (default), open, partial, overdue, overpaid, settled or all"),
        ("client_id" = Option<Uuid>, Query, description = "Only invoices for this client"),
        ("limit" = Option<i64>, Query, description = "Page size, clamped to 1..=200, default 50"),
        ("offset" = Option<i64>, Query, description = "Number of matches to skip, default 0"),
    ),
    responses(
        (status = 200, description = "Matching invoices by due date, with totals over all matches", body = ReceivablesPage),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_receivables(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiQuery(query): ApiQuery<ReceivablesQuery>,
) -> Result<Json<ReceivablesPage>, ApiError> {
    readable(&current)?;
    let page = payments::receivables(db_of(&state)?, current.tenant, query).await?;
    Ok(Json(page))
}
