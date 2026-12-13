use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use commands::execute;
use einvoice::parties::participant_for;
use kernel::{Actor, ActorKind, AppError, Permission};
use peppol::{
    ApError, ParticipantId, Reachability, SendViaPeppol, Transmission, list_transmissions,
};
use serde::Serialize;
use tokio::time::error::Elapsed;
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::extract::ApiPath;
use crate::routes::einvoice::allowed;
use crate::routes::members::path_id;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const DOCUMENT_PEPPOL_PATH: &str = "/api/v1/documents/{id}/peppol";
pub const CLIENT_PEPPOL_PATH: &str = "/api/v1/clients/{id}/peppol";
pub const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PeppolReachability {
    Reachable,
    NotRegistered,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct PeppolLookup {
    pub participant: Option<String>,
    pub reachability: PeppolReachability,
    pub document_types: Vec<String>,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(DOCUMENT_PEPPOL_PATH, get(list_peppol).post(send_via_peppol))
        .route(CLIENT_PEPPOL_PATH, get(lookup_peppol))
}

pub fn verdict(
    answer: Result<Result<Reachability, ApError>, Elapsed>,
) -> (PeppolReachability, Vec<String>) {
    match answer {
        Ok(Ok(Reachability::Reachable { document_types })) => {
            (PeppolReachability::Reachable, document_types)
        }
        Ok(Ok(Reachability::NotRegistered)) => (PeppolReachability::NotRegistered, Vec::new()),
        _ => (PeppolReachability::Unknown, Vec::new()),
    }
}

#[utoipa::path(
    post,
    path = DOCUMENT_PEPPOL_PATH,
    tag = "documents",
    params(
        ("id" = Uuid, Path, description = "Issued invoice or credit note id"),
    ),
    responses(
        (status = 201, description = "Transmission queued for sending via Peppol", body = Transmission),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn send_via_peppol(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<(StatusCode, Json<Transmission>), ApiError> {
    let command = SendViaPeppol {
        document_id: path_id(&id)?,
    };
    let actor = Actor {
        user_id: current.user_id,
        kind: ActorKind::Human,
    };
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let queued = execute(db, actor, current.tenant, current.role, command).await?;
    Ok((StatusCode::CREATED, Json(queued)))
}

#[utoipa::path(
    get,
    path = DOCUMENT_PEPPOL_PATH,
    tag = "documents",
    params(("id" = Uuid, Path, description = "Document id")),
    responses(
        (status = 200, description = "The Peppol transmissions of the document, newest first", body = Vec<Transmission>),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_peppol(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Vec<Transmission>>, ApiError> {
    let id = path_id(&id)?;
    allowed(current.role, Permission::DocumentsRead)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    Ok(Json(list_transmissions(db, current.tenant, id).await?))
}

#[utoipa::path(
    get,
    path = CLIENT_PEPPOL_PATH,
    tag = "clients",
    params(("id" = Uuid, Path, description = "Client id")),
    responses(
        (status = 200, description = "The client's Peppol participant and whether the access point can reach it", body = PeppolLookup),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn lookup_peppol(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<PeppolLookup>, ApiError> {
    let id = path_id(&id)?;
    allowed(current.role, Permission::ClientsRead)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let client = clients::get_client(db, current.tenant, id).await?;
    let coc = client.coc_number.as_deref();
    let Some((scheme, value)) = participant_for(coc, client.vat_number.as_deref()) else {
        return Ok(Json(PeppolLookup {
            participant: None,
            reachability: PeppolReachability::Unknown,
            document_types: Vec::new(),
        }));
    };
    let participant = ParticipantId::new(scheme, value).map_err(AppError::from)?;
    let answer = tokio::time::timeout(LOOKUP_TIMEOUT, state.peppol.lookup(&participant)).await;
    let (reachability, document_types) = verdict(answer);
    Ok(Json(PeppolLookup {
        participant: Some(participant.to_string()),
        reachability,
        document_types,
    }))
}
