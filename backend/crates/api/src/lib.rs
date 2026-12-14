pub mod client;
pub mod codes;
mod context;
pub mod error_response;
pub mod extract;
pub mod idempotency;
pub mod openapi;
pub mod request_id;
pub mod routes;
pub mod security;
pub mod session;
pub mod web_app;

use std::sync::Arc;
use std::time::{Duration, Instant};

use ai::{DemoProvider, SharedProvider};
use axum::Router;
use axum::body::Body;
use axum::extract::DefaultBodyLimit;
use axum::http::{Request, Response, StatusCode};
use axum::middleware;
use config::{AiSettings, AppIdentity, Settings};
use db::Db;
use peppol::{DisabledAccessPoint, SharedAccessPoint};
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;
use tracing::Span;

use crate::idempotency::Idempotency;
use crate::routes::imports::IMPORT_BODY_LIMIT_BYTES;

pub use auth::account_mail;
pub use auth::{BreachList, PasswordPolicy};
pub use error_response::ApiError;
pub use request_id::RequestId;

pub const AI_TIMEOUT_MARGIN: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct AppState {
    pub identity: AppIdentity,
    pub settings: Settings,
    pub started_at: Instant,
    pub db: Option<Db>,
    pub ai: SharedProvider,
    pub ai_settings: AiSettings,
    pub password_policy: Arc<PasswordPolicy>,
    pub peppol: SharedAccessPoint,
}

impl AppState {
    pub fn new(identity: AppIdentity, settings: Settings, db: Option<Db>) -> Self {
        let password_policy = Arc::new(PasswordPolicy::new(identity.name.clone(), None));
        AppState {
            identity,
            settings,
            started_at: Instant::now(),
            db,
            ai: Arc::new(DemoProvider),
            ai_settings: AiSettings::default(),
            password_policy,
            peppol: Arc::new(DisabledAccessPoint),
        }
    }

    pub fn with_ai(mut self, provider: SharedProvider) -> Self {
        self.ai = provider;
        self
    }

    pub fn with_ai_settings(mut self, settings: AiSettings) -> Self {
        self.ai_settings = settings;
        self
    }

    pub fn with_password_policy(mut self, policy: PasswordPolicy) -> Self {
        self.password_policy = Arc::new(policy);
        self
    }

    pub fn with_peppol(mut self, access_point: SharedAccessPoint) -> Self {
        self.peppol = access_point;
        self
    }
}

pub fn build_router(state: AppState) -> Router {
    let settings = &state.settings;
    let limit = settings.body_limit_bytes;
    let timeout = settings.request_timeout;
    let general = group(routes::router(settings), &state, limit, timeout);
    let imports = group(
        routes::imports::router(),
        &state,
        IMPORT_BODY_LIMIT_BYTES,
        timeout,
    );
    let rompslomp = group(
        routes::rompslomp::router(),
        &state,
        limit,
        settings.import_timeout,
    );
    let ai_timeout = state.ai_settings.timeout + AI_TIMEOUT_MARGIN;
    let chat = group(
        routes::ai_chat::router()
            .merge(routes::ai_quote::router())
            .merge(routes::inbox::extract_router()),
        &state,
        limit,
        ai_timeout,
    );
    let mcp = bounded(
        routes::mcp::router().layer(middleware::from_fn(error_response::render_errors)),
        limit,
        timeout,
    );
    let oauth = bounded(
        routes::oauth::router().layer(middleware::from_fn(error_response::render_errors)),
        limit,
        timeout,
    );
    let xlsx = group(
        routes::rompslomp_xlsx::router(),
        &state,
        IMPORT_BODY_LIMIT_BYTES,
        settings.import_timeout,
    );
    let bank = group(
        routes::bank::router(),
        &state,
        routes::bank::BANK_BODY_LIMIT_BYTES,
        timeout,
    );
    let inbox_upload = group(
        routes::inbox_upload::router(),
        &state,
        routes::inbox_upload::INBOX_BODY_LIMIT_BYTES,
        timeout,
    );
    let router = general
        .merge(imports)
        .merge(bank)
        .merge(inbox_upload)
        .merge(rompslomp)
        .merge(xlsx)
        .merge(chat)
        .merge(mcp)
        .merge(oauth);
    let router = web_app::reserve(router)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            session::csrf::require_csrf,
        ))
        .with_state(state.clone());
    shared_layers(router, &state)
}

fn group<S: Clone + Send + Sync + 'static>(
    router: Router<S>,
    state: &AppState,
    limit: usize,
    timeout: Duration,
) -> Router<S> {
    let idempotency = Idempotency::new(state.clone(), limit, timeout);
    let router = router
        .layer(middleware::from_fn(error_response::render_errors))
        .layer(middleware::from_fn_with_state(
            idempotency,
            idempotency::guard,
        ));
    bounded(router, limit, timeout)
}

fn bounded<S: Clone + Send + Sync + 'static>(
    router: Router<S>,
    limit: usize,
    timeout: Duration,
) -> Router<S> {
    router
        .layer(RequestBodyLimitLayer::new(limit))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            timeout,
        ))
}

pub fn apply_layers(router: Router, state: &AppState) -> Router {
    let settings = &state.settings;
    let router = group(
        router,
        state,
        settings.body_limit_bytes,
        settings.request_timeout,
    );
    shared_layers(router, state)
}

fn shared_layers(router: Router, state: &AppState) -> Router {
    let router = router
        .layer(DefaultBodyLimit::disable())
        .layer(CatchPanicLayer::custom(error_response::panic_response))
        .layer(middleware::from_fn(error_response::render_errors));
    let router = security::apply_headers(router, &state.settings);
    web_app::serve(router, &state.settings.web)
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
    let latency_ms = u64::try_from(latency.as_millis()).unwrap_or(u64::MAX);
    span.record("latency_ms", latency_ms);
    tracing::info!("request completed");
}
