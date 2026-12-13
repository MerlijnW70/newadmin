use axum::extract::State;
use axum::routing::{get, put};
use axum::{Json, Router};
use commands::{Command, PERMISSION_DENIED, execute};
use kernel::{Actor, ActorKind, AppError, Permission, role_allows};
use numbering::{Kind, Numbering, SeriesView, SetNext, UpdateSeries, get_numbering};
use serde::Deserialize;
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::extract::{ApiJson, ApiPath};
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const NUMBERING_PATH: &str = "/api/v1/numbering";
pub const SERIES_PATH: &str = "/api/v1/numbering/{kind}";
pub const NEXT_PATH: &str = "/api/v1/numbering/{kind}/next";

#[derive(Debug, Deserialize, ToSchema)]
pub struct SeriesBody {
    version: i32,
    template: String,
    reset: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NextBody {
    period_date: Option<String>,
    next: u32,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(NUMBERING_PATH, get(numbering))
        .route(SERIES_PATH, put(update_series))
        .route(NEXT_PATH, put(set_next))
}

async fn run<C: Command>(
    state: &AppState,
    current: CurrentTenant,
    command: C,
) -> Result<C::Output, ApiError> {
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    Ok(execute(db, actor, current.tenant, current.role, command).await?)
}

#[utoipa::path(
    get,
    path = NUMBERING_PATH,
    tag = "numbering",
    responses(
        (status = 200, description = "Numbering series with their next numbers", body = Numbering),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn numbering(
    State(state): State<AppState>,
    current: CurrentTenant,
) -> Result<Json<Numbering>, ApiError> {
    if !role_allows(current.role, Permission::DocumentsRead) {
        return Err(AppError::Denied {
            code: PERMISSION_DENIED,
        }
        .into());
    }
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    Ok(Json(get_numbering(db, current.tenant).await?))
}

#[utoipa::path(
    put,
    path = SERIES_PATH,
    tag = "numbering",
    params(("kind" = Kind, Path, description = "Document kind")),
    request_body = SeriesBody,
    responses(
        (status = 200, description = "Numbering series saved", body = SeriesView),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn update_series(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(kind): ApiPath<String>,
    ApiJson(body): ApiJson<SeriesBody>,
) -> Result<Json<SeriesView>, ApiError> {
    let command = UpdateSeries {
        kind: Kind::parse(&kind)?,
        expected_version: body.version,
        template: body.template,
        reset: body.reset,
    };
    Ok(Json(run(&state, current, command).await?))
}

#[utoipa::path(
    put,
    path = NEXT_PATH,
    tag = "numbering",
    params(("kind" = Kind, Path, description = "Document kind")),
    request_body = NextBody,
    responses(
        (status = 200, description = "Next number set", body = SeriesView),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn set_next(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(kind): ApiPath<String>,
    ApiJson(body): ApiJson<NextBody>,
) -> Result<Json<SeriesView>, ApiError> {
    let command = SetNext {
        kind: Kind::parse(&kind)?,
        period_date: body.period_date,
        next: body.next,
    };
    Ok(Json(run(&state, current, command).await?))
}
