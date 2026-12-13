use axum::Json;
use axum::extract::State;
use kernel::date::BUSINESS_TZ;
use serde::Serialize;
use utoipa::ToSchema;

use crate::AppState;
use crate::error_response::ErrorResponse;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct MetaBody {
    pub name: String,
    pub slug: String,
    pub version: String,
    pub business_time_zone: String,
}

#[utoipa::path(
    get,
    path = "/api/v1/meta",
    tag = "system",
    responses(
        (status = 200, description = "Application identity and version", body = MetaBody),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
)]
pub async fn meta(State(state): State<AppState>) -> Json<MetaBody> {
    Json(MetaBody {
        name: state.identity.name,
        slug: state.identity.slug,
        version: env!("CARGO_PKG_VERSION").to_string(),
        business_time_zone: BUSINESS_TZ.to_string(),
    })
}
