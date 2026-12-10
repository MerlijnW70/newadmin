pub mod audit;
pub mod auth;
pub mod health;
pub mod members;
pub mod meta;
pub mod organization;

use axum::Router;
use axum::routing::get;

use crate::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/health", get(health::health))
        .route("/ready", get(health::ready))
        .route("/api/v1/meta", get(meta::meta))
        .merge(auth::router())
        .merge(organization::router())
        .merge(audit::router())
        .merge(members::router())
}
