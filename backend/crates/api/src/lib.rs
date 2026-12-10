pub mod error_response;
pub mod openapi;
pub mod request_id;
pub mod routes;
pub mod security;
pub mod session;

use std::time::Instant;

use axum::Router;
use axum::body::Body;
use axum::extract::DefaultBodyLimit;
use axum::http::{Request, Response, StatusCode};
use axum::middleware;
use config::{AppIdentity, Settings};
use db::Db;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;
use tracing::Span;

use crate::routes::imports::IMPORT_BODY_LIMIT_BYTES;

pub use error_response::ApiError;
pub use request_id::RequestId;

#[derive(Debug, Clone)]
pub struct AppState {
    pub identity: AppIdentity,
    pub settings: Settings,
    pub started_at: Instant,
    pub db: Option<Db>,
}

impl AppState {
    pub fn new(identity: AppIdentity, settings: Settings, db: Option<Db>) -> Self {
        AppState {
            identity,
            settings,
            started_at: Instant::now(),
            db,
        }
    }
}

pub fn build_router(state: AppState) -> Router {
    let limit = state.settings.body_limit_bytes;
    let general = limit_body(routes::router(&state.settings), limit);
    let imports = limit_body(routes::imports::router(), IMPORT_BODY_LIMIT_BYTES);
    let router = general
        .merge(imports)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            session::csrf::require_csrf,
        ))
        .with_state(state.clone());
    shared_layers(router, &state)
}

fn limit_body<S: Clone + Send + Sync + 'static>(router: Router<S>, limit: usize) -> Router<S> {
    router.layer(RequestBodyLimitLayer::new(limit))
}

pub fn apply_layers(router: Router, state: &AppState) -> Router {
    shared_layers(limit_body(router, state.settings.body_limit_bytes), state)
}

fn shared_layers(router: Router, state: &AppState) -> Router {
    let router = router
        .layer(DefaultBodyLimit::disable())
        .layer(CatchPanicLayer::custom(error_response::panic_response))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            state.settings.request_timeout,
        ))
        .layer(middleware::from_fn(error_response::render_errors));
    security::apply_headers(router, &state.settings)
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(request_span)
                .on_response(record_response),
        )
        .layer(middleware::from_fn(request_id::assign_request_id))
}

fn request_span(request: &Request<Body>) -> Span {
    let request_id = request
        .extensions()
        .get::<RequestId>()
        .map(RequestId::as_str)
        .unwrap_or_default();
    tracing::info_span!(
        "request",
        method = %request.method(),
        path = %request.uri().path(),
        request_id = %request_id,
        status = tracing::field::Empty,
        latency_ms = tracing::field::Empty,
    )
}

fn record_response(response: &Response<Body>, latency: std::time::Duration, span: &Span) {
    span.record("status", response.status().as_u16());
    span.record("latency_ms", latency.as_millis() as u64);
    tracing::info!("request completed");
}
