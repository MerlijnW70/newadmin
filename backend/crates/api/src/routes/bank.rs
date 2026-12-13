use axum::body::Bytes;
use axum::extract::State;
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use bank::{
    Allocation, AutoMatchResult, BankStatement, BankTransaction, IgnoreTransaction,
    ImportStatement, ImportedStatements, MatchTransaction, TransactionsPage, TransactionsQuery,
    UnmatchTransaction,
};
use commands::{PERMISSION_DENIED, execute};
use db::Db;
use kernel::{Actor, ActorKind, AppError, Permission, role_allows};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::extract::{ApiJson, ApiPath, ApiQuery};
use crate::routes::members::path_id;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const BANK_BODY_LIMIT_BYTES: usize = 10 * 1024 * 1024;
pub const STATEMENTS_PATH: &str = "/api/v1/bank/statements";
pub const AUTO_MATCH_PATH: &str = "/api/v1/bank/statements/{id}/auto-match";
pub const TRANSACTIONS_PATH: &str = "/api/v1/bank/transactions";
pub const MATCH_PATH: &str = "/api/v1/bank/transactions/{id}/match";
pub const IGNORE_PATH: &str = "/api/v1/bank/transactions/{id}/ignore";
pub const UNMATCH_PATH: &str = "/api/v1/bank/transactions/{id}/unmatch";
pub const XML_CONTENT_TYPE: &str = "application/xml";

#[derive(ToSchema)]
#[schema(value_type = String, format = Binary)]
pub struct CamtFile(pub Vec<u8>);

#[derive(Debug, Deserialize, ToSchema)]
pub struct MatchBody {
    allocations: Vec<Allocation>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ReasonBody {
    reason: String,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(STATEMENTS_PATH, get(list_statements).post(import_statement))
        .route(AUTO_MATCH_PATH, post(auto_match))
        .route(TRANSACTIONS_PATH, get(list_transactions))
        .route(MATCH_PATH, post(match_transaction))
        .route(IGNORE_PATH, post(ignore_transaction))
        .route(UNMATCH_PATH, post(unmatch_transaction))
}

fn db_of(state: &AppState) -> Result<&Db, AppError> {
    state.db.as_ref().ok_or(AppError::Unavailable)
}

fn issuing(current: &CurrentTenant) -> Result<(), AppError> {
    if role_allows(current.role, Permission::InvoicesIssue) {
        Ok(())
    } else {
        Err(AppError::Denied {
            code: PERMISSION_DENIED,
        })
    }
}

fn human(current: &CurrentTenant) -> Actor {
    Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    }
}

pub fn is_xml(headers: &HeaderMap) -> bool {
    let value = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok());
    let media = value.and_then(|value| value.split(';').next());
    media.is_some_and(|media| media.trim().eq_ignore_ascii_case(XML_CONTENT_TYPE))
}

#[utoipa::path(
    post,
    path = STATEMENTS_PATH,
    tag = "bank",
    request_body(
        content = inline(CamtFile),
        content_type = "application/xml",
        description = "A CAMT.053 bank statement file"
    ),
    responses(
        (status = 201, description = "Every statement in the file imported", body = ImportedStatements),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn import_statement(
    State(state): State<AppState>,
    current: CurrentTenant,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<ImportedStatements>), ApiError> {
    if !is_xml(&headers) {
        return Err(AppError::UnsupportedMediaType.into());
    }
    let db = db_of(&state)?;
    let command = ImportStatement::read(&body).await?;
    let actor = human(&current);
    let imported = execute(db, actor, current.tenant, current.role, command).await?;
    Ok((StatusCode::CREATED, Json(imported)))
}

#[utoipa::path(
    get,
    path = STATEMENTS_PATH,
    tag = "bank",
    responses(
        (status = 200, description = "Imported statements, newest first, with transaction counts per status", body = Vec<BankStatement>),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_statements(
    State(state): State<AppState>,
    current: CurrentTenant,
) -> Result<Json<Vec<BankStatement>>, ApiError> {
    issuing(&current)?;
    let found = bank::list_statements(db_of(&state)?, current.tenant).await?;
    Ok(Json(found))
}

#[utoipa::path(
    get,
    path = TRANSACTIONS_PATH,
    tag = "bank",
    params(
        ("status" = Option<String>, Query, description = "unmatched, matched or ignored"),
        ("statement_id" = Option<Uuid>, Query, description = "Only transactions of this statement"),
        ("limit" = Option<i64>, Query, description = "Page size, clamped to 1..=200, default 50"),
        ("offset" = Option<i64>, Query, description = "Number of matches to skip, default 0"),
    ),
    responses(
        (status = 200, description = "Transactions by booking date and position, with match suggestions", body = TransactionsPage),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_transactions(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiQuery(query): ApiQuery<TransactionsQuery>,
) -> Result<Json<TransactionsPage>, ApiError> {
    issuing(&current)?;
    let page = bank::list_transactions(db_of(&state)?, current.tenant, query).await?;
    Ok(Json(page))
}

#[utoipa::path(
    post,
    path = MATCH_PATH,
    tag = "bank",
    params(("id" = Uuid, Path, description = "Bank transaction id")),
    request_body = MatchBody,
    responses(
        (status = 200, description = "Payments recorded and the transaction matched", body = BankTransaction),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn match_transaction(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<MatchBody>,
) -> Result<Json<BankTransaction>, ApiError> {
    let input = MatchTransaction {
        transaction_id: path_id(&id)?,
        allocations: body.allocations,
    };
    let db = db_of(&state)?;
    let actor = human(&current);
    let matched = bank::match_transaction(db, actor, current.tenant, current.role, input).await?;
    Ok(Json(matched))
}

#[utoipa::path(
    post,
    path = IGNORE_PATH,
    tag = "bank",
    params(("id" = Uuid, Path, description = "Bank transaction id")),
    request_body = ReasonBody,
    responses(
        (status = 200, description = "Transaction ignored", body = BankTransaction),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn ignore_transaction(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<ReasonBody>,
) -> Result<Json<BankTransaction>, ApiError> {
    let command = IgnoreTransaction {
        transaction_id: path_id(&id)?,
        reason: body.reason,
    };
    let db = db_of(&state)?;
    let actor = human(&current);
    let ignored = execute(db, actor, current.tenant, current.role, command).await?;
    Ok(Json(ignored))
}

#[utoipa::path(
    post,
    path = UNMATCH_PATH,
    tag = "bank",
    params(("id" = Uuid, Path, description = "Bank transaction id")),
    request_body = ReasonBody,
    responses(
        (status = 200, description = "Linked payments voided and the transaction reopened", body = BankTransaction),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn unmatch_transaction(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(body): ApiJson<ReasonBody>,
) -> Result<Json<BankTransaction>, ApiError> {
    let input = UnmatchTransaction {
        transaction_id: path_id(&id)?,
        reason: body.reason,
    };
    let db = db_of(&state)?;
    let actor = human(&current);
    let reopened =
        bank::unmatch_transaction(db, actor, current.tenant, current.role, input).await?;
    Ok(Json(reopened))
}

#[utoipa::path(
    post,
    path = AUTO_MATCH_PATH,
    tag = "bank",
    params(("id" = Uuid, Path, description = "Bank statement id")),
    responses(
        (status = 200, description = "Transactions matched to their single exact suggestion", body = AutoMatchResult),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn auto_match(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<AutoMatchResult>, ApiError> {
    let statement_id = path_id(&id)?;
    let db = db_of(&state)?;
    let actor = human(&current);
    let result = bank::auto_match(db, actor, current.tenant, current.role, statement_id).await?;
    Ok(Json(result))
}
