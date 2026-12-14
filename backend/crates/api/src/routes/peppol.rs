use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use commands::execute;
use kernel::{Actor, Permission};
use peppol::{PeppolLookup, SendViaPeppol, Transmission, list_transmissions, lookup_client};

use crate::error_response::ErrorResponse;
use crate::extract::ApiPath;
use crate::routes::einvoice::allowed;
use crate::routes::members::path_id;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const DOCUMENT_PEPPOL_PATH: &str = "/api/v1/documents/{id}/peppol";
pub const CLIENT_PEPPOL_PATH: &str = "/api/v1/clients/{id}/peppol";

pub fn router() -> Router<AppState> {
    Router::new()
        .route(DOCUMENT_PEPPOL_PATH, get(list_peppol).post(send_via_peppol))
        .route(CLIENT_PEPPOL_PATH, get(lookup_peppol))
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
    let actor = Actor::human(current.user_id);
    let db = state.db()?;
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
    let db = state.db()?;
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
    let db = state.db()?;
    let client = clients::get_client(db, current.tenant, id).await?;
    let coc = client.coc_number.as_deref();
    let vat = client.vat_number.as_deref();
    Ok(Json(lookup_client(coc, vat, state.peppol.as_ref()).await?))
}
