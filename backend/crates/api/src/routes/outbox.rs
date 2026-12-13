use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use commands::{PERMISSION_DENIED, execute};
use kernel::{Actor, ActorKind, AppError, Permission, role_allows};
use outbox::{DeliveryEntry, RetryDelivery};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::extract::{ApiPath, ApiQuery};
use crate::routes::members::path_id;
use crate::session::{CurrentTenant, RecentTenant};
use crate::{ApiError, AppState};

pub const DELIVERIES_PATH: &str = "/api/v1/outbox/deliveries";
pub const RETRY_PATH: &str = "/api/v1/outbox/deliveries/{event_id}/{handler}/retry";

#[derive(Debug, Deserialize)]
pub struct DeliveriesQuery {
    status: Option<String>,
    limit: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DeliveriesBody {
    deliveries: Vec<DeliveryEntry>,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(DELIVERIES_PATH, get(list_deliveries))
        .route(RETRY_PATH, post(retry_delivery))
}

#[utoipa::path(
    get,
    path = DELIVERIES_PATH,
    tag = "outbox",
    params(
        ("status" = Option<String>, Query, description = "pending, delivered or dead; every status when absent"),
        ("limit" = Option<i64>, Query, description = "Maximum number of deliveries, clamped to 1..=200, default 50"),
    ),
    responses(
        (status = 200, description = "Deliveries of this organization's events, newest event first", body = DeliveriesBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_deliveries(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiQuery(query): ApiQuery<DeliveriesQuery>,
) -> Result<Json<DeliveriesBody>, ApiError> {
    if !role_allows(current.role, Permission::OrgManage) {
        return Err(AppError::Denied {
            code: PERMISSION_DENIED,
        }
        .into());
    }
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let status = query.status.as_deref();
    let deliveries = outbox::list_deliveries(db, current.tenant, status, query.limit).await?;
    Ok(Json(DeliveriesBody { deliveries }))
}

#[utoipa::path(
    post,
    path = RETRY_PATH,
    tag = "outbox",
    params(
        ("event_id" = Uuid, Path, description = "Event id"),
        ("handler" = String, Path, description = "Handler name"),
    ),
    responses(
        (status = 200, description = "Dead delivery reset to pending", body = DeliveryEntry),
        (status = 403, description = "Forbidden; reauth_required when the last sign-in or re-authentication is more than 10 minutes old", body = ErrorResponse),
        (status = 404, description = "No such delivery in this organization", body = ErrorResponse),
        (status = 409, description = "delivery_not_dead when the delivery is not dead", body = ErrorResponse),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn retry_delivery(
    State(state): State<AppState>,
    RecentTenant(current): RecentTenant,
    ApiPath((event_id, handler)): ApiPath<(String, String)>,
) -> Result<Json<DeliveryEntry>, ApiError> {
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    let command = RetryDelivery {
        event_id: path_id(&event_id)?,
        handler,
    };
    let output = execute(db, actor, current.tenant, current.role, command).await?;
    Ok(Json(output))
}
