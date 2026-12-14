use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use clients::{
    AddContact, Contact, ContactInput, MakePrimaryContact, RemoveContact, UpdateContact,
    list_contacts,
};
use commands::{Command, execute};
use kernel::{Actor, AppError, Permission};
use serde::Deserialize;
use sqlx::types::Uuid;
use utoipa::{IntoParams, ToSchema};

use crate::error_response::ErrorResponse;
use crate::extract::{ApiJson, ApiPath, ApiQuery};
use crate::routes::einvoice::allowed;
use crate::routes::members::path_id;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const CONTACTS_PATH: &str = "/api/v1/clients/{id}/contacts";
pub const CONTACT_PATH: &str = "/api/v1/clients/{id}/contacts/{contact_id}";
pub const PRIMARY_PATH: &str = "/api/v1/clients/{id}/contacts/{contact_id}/primary";

#[derive(Debug, Deserialize, ToSchema)]
pub struct ContactBody {
    version: i32,
    contact: ContactInput,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ContactVersionBody {
    version: i32,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ContactVersionQuery {
    version: i32,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(CONTACTS_PATH, get(list_client_contacts).post(add_contact))
        .route(CONTACT_PATH, put(update_contact).delete(remove_contact))
        .route(PRIMARY_PATH, post(make_primary_contact))
}

async fn owned(
    state: &AppState,
    current: &CurrentTenant,
    (id, contact_id): (String, String),
) -> Result<Uuid, ApiError> {
    let client_id = path_id(&id)?;
    let contact_id = path_id(&contact_id)?;
    let contacts = list_contacts(state.db()?, current.tenant, client_id).await?;
    if contacts.iter().any(|contact| contact.id == contact_id) {
        Ok(contact_id)
    } else {
        Err(AppError::NotFound.into())
    }
}

async fn run<C: Command>(
    state: &AppState,
    current: CurrentTenant,
    command: C,
) -> Result<C::Output, ApiError> {
    let actor = Actor::human(current.user_id);
    let db = state.db()?;
    Ok(execute(db, actor, current.tenant, current.role, command).await?)
}

#[utoipa::path(
    get,
    path = CONTACTS_PATH,
    tag = "clients",
    params(("id" = Uuid, Path, description = "Client id")),
    responses(
        (status = 200, description = "The contacts of the client, primary contact first, then in order of adding", body = Vec<Contact>),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn list_client_contacts(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<Json<Vec<Contact>>, ApiError> {
    let id = path_id(&id)?;
    allowed(current.role, Permission::ClientsRead)?;
    Ok(Json(list_contacts(state.db()?, current.tenant, id).await?))
}

#[utoipa::path(
    post,
    path = CONTACTS_PATH,
    tag = "clients",
    params(("id" = Uuid, Path, description = "Client id")),
    request_body = ContactInput,
    responses(
        (status = 201, description = "Contact added; the first contact of a client becomes its primary contact", body = Contact),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn add_contact(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
    ApiJson(input): ApiJson<ContactInput>,
) -> Result<(StatusCode, Json<Contact>), ApiError> {
    let command = AddContact {
        client_id: path_id(&id)?,
        input,
    };
    let contact = run(&state, current, command).await?;
    Ok((StatusCode::CREATED, Json(contact)))
}

#[utoipa::path(
    put,
    path = CONTACT_PATH,
    tag = "clients",
    params(
        ("id" = Uuid, Path, description = "Client id"),
        ("contact_id" = Uuid, Path, description = "Contact id"),
    ),
    request_body = ContactBody,
    responses(
        (status = 200, description = "Contact updated", body = Contact),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn update_contact(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(ids): ApiPath<(String, String)>,
    ApiJson(body): ApiJson<ContactBody>,
) -> Result<Json<Contact>, ApiError> {
    let command = UpdateContact {
        id: owned(&state, &current, ids).await?,
        expected_version: body.version,
        input: body.contact,
    };
    Ok(Json(run(&state, current, command).await?))
}

#[utoipa::path(
    delete,
    path = CONTACT_PATH,
    tag = "clients",
    params(
        ("id" = Uuid, Path, description = "Client id"),
        ("contact_id" = Uuid, Path, description = "Contact id"),
        ContactVersionQuery,
    ),
    responses(
        (status = 200, description = "Contact removed", body = Contact),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn remove_contact(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(ids): ApiPath<(String, String)>,
    ApiQuery(query): ApiQuery<ContactVersionQuery>,
) -> Result<Json<Contact>, ApiError> {
    let command = RemoveContact {
        id: owned(&state, &current, ids).await?,
        expected_version: query.version,
    };
    Ok(Json(run(&state, current, command).await?))
}

#[utoipa::path(
    post,
    path = PRIMARY_PATH,
    tag = "clients",
    params(
        ("id" = Uuid, Path, description = "Client id"),
        ("contact_id" = Uuid, Path, description = "Contact id"),
    ),
    request_body = ContactVersionBody,
    responses(
        (status = 200, description = "The contact is now the primary contact of its client", body = Contact),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [], "csrf_header" = [])),
)]
async fn make_primary_contact(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(ids): ApiPath<(String, String)>,
    ApiJson(body): ApiJson<ContactVersionBody>,
) -> Result<Json<Contact>, ApiError> {
    let command = MakePrimaryContact {
        id: owned(&state, &current, ids).await?,
        expected_version: body.version,
    };
    Ok(Json(run(&state, current, command).await?))
}
