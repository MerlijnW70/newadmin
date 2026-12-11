use std::time::Duration;

use axum::body::{Body, to_bytes};
use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use commands::IdempotencyClaim;
use db::Db;
use kernel::{AppError, TenantId};
use uuid::Uuid;

use crate::idempotency::store::{self, Claimed, KeyScope, STORED_HEADERS, StoredResponse};
use crate::idempotency::{
    IDEMPOTENCY_KEY, IDEMPOTENT_REPLAYED, Refusal, fingerprint, is_valid_key,
};
use crate::session::extract::CurrentTenant;
use crate::{ApiError, AppState, RequestId};

pub const LEASE_MARGIN: Duration = Duration::from_secs(30);
const USER_SCOPED: [&str; 5] = [
    "/api/v1/auth/",
    "/api/v1/account/",
    "/api/v1/invitations/",
    "/api/v1/agents/",
    "/api/v1/oauth/",
];

#[derive(Clone)]
pub struct Idempotency {
    state: AppState,
    body_limit: usize,
    lease: Duration,
}

impl Idempotency {
    pub fn new(state: AppState, body_limit: usize, timeout: Duration) -> Idempotency {
        Idempotency {
            state,
            body_limit,
            lease: timeout + LEASE_MARGIN,
        }
    }
}

fn is_mutating(method: &Method) -> bool {
    [Method::POST, Method::PUT, Method::PATCH, Method::DELETE].contains(method)
}

pub fn is_unsupported(path: &str) -> bool {
    USER_SCOPED.iter().any(|prefix| path.starts_with(prefix))
}

fn request_id(parts: &Parts) -> String {
    parts
        .extensions
        .get::<RequestId>()
        .map(|id| id.as_str().to_owned())
        .unwrap_or_default()
}

pub async fn guard(State(config): State<Idempotency>, request: Request, next: Next) -> Response {
    let db = match &config.state.db {
        Some(db)
            if is_mutating(request.method()) && request.headers().contains_key(IDEMPOTENCY_KEY) =>
        {
            db.clone()
        }
        _ => return next.run(request).await,
    };
    let (mut parts, body) = request.into_parts();
    let request_id = request_id(&parts);
    if is_unsupported(parts.uri.path()) {
        return Refusal::NotSupported.render(&request_id);
    }
    let current = match CurrentTenant::from_request_parts(&mut parts, &config.state).await {
        Ok(current) => current,
        Err(error) => return error.into_response(),
    };
    let key = parts
        .headers
        .get(IDEMPOTENCY_KEY)
        .map(HeaderValue::as_bytes);
    let Some(key) = key.filter(|key| is_valid_key(key)) else {
        return Refusal::KeyInvalid.render(&request_id);
    };
    let key = String::from_utf8_lossy(key).into_owned();
    let Ok(bytes) = to_bytes(body, config.body_limit).await else {
        return ApiError(AppError::PayloadTooLarge).into_response();
    };
    let path = parts.uri.path_and_query().map_or("", |path| path.as_str());
    let print = fingerprint(parts.method.as_str(), path, &bytes);
    let scope = KeyScope {
        tenant: current.tenant,
        user: current.user_id,
        key: &key,
    };
    match store::claim(&db, scope, &print, config.lease).await {
        Ok(Claimed::Run(id)) => {
            let request = Request::from_parts(parts, Body::from(bytes));
            run(&db, current.tenant, id, request, next).await
        }
        Ok(Claimed::Replay(stored)) => replay(stored),
        Ok(Claimed::Refused(refusal)) => refusal.render(&request_id),
        Err(error) => ApiError(error).into_response(),
    }
}

async fn run(db: &Db, tenant: TenantId, id: Uuid, request: Request, next: Next) -> Response {
    let claim = IdempotencyClaim { id };
    let response = commands::idempotency::scope(claim, next.run(request)).await;
    let (parts, body) = response.into_parts();
    let bytes = match to_bytes(body, usize::MAX).await {
        Ok(bytes) => bytes,
        Err(error) => {
            let failed = AppError::Internal(error.to_string());
            finish(db, tenant, id, failed.status_code(), Vec::new(), Vec::new()).await;
            return ApiError(failed).into_response();
        }
    };
    let headers = STORED_HEADERS
        .iter()
        .filter_map(|name| {
            let value = parts.headers.get(*name)?.to_str().ok()?;
            Some((name.to_string(), value.to_string()))
        })
        .collect();
    finish(
        db,
        tenant,
        id,
        parts.status.as_u16(),
        headers,
        bytes.to_vec(),
    )
    .await;
    Response::from_parts(parts, Body::from(bytes))
}

async fn finish(
    db: &Db,
    tenant: TenantId,
    id: Uuid,
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
) {
    let stored = StoredResponse {
        status,
        headers,
        body,
    };
    if let Err(error) = store::finish(db, tenant, id, &stored).await {
        tracing::error!(error = %error, "idempotency response not stored");
    }
}

fn replay(stored: StoredResponse) -> Response {
    let mut response = Response::new(Body::from(stored.body));
    *response.status_mut() =
        StatusCode::from_u16(stored.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    for (name, value) in stored.headers {
        if let (Ok(name), Ok(value)) = (name.parse::<HeaderName>(), HeaderValue::from_str(&value)) {
            response.headers_mut().insert(name, value);
        }
    }
    response
        .headers_mut()
        .insert(IDEMPOTENT_REPLAYED, HeaderValue::from_static("true"));
    response
}

#[cfg(test)]
mod tests {
    use config::{AppIdentity, Settings};

    use super::*;

    #[test]
    fn the_lease_is_the_group_timeout_plus_thirty_seconds() {
        let identity = AppIdentity {
            name: "Test App".into(),
            slug: "test-app".into(),
        };
        let settings = Settings::from_lookup(&|_| None).unwrap();
        let state = AppState::new(identity, settings, None);
        let config = Idempotency::new(state, 2048, Duration::from_secs(45));
        assert_eq!(config.lease, Duration::from_secs(75));
        assert_eq!(config.body_limit, 2048);
    }
}
