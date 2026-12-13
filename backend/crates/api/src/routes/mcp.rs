use agents::{AGENT_TOKEN_INVALID, AgentPrincipal, RateDecision, hit, resolve_at};
use axum::Json;
use axum::Router;
use axum::body::to_bytes;
use axum::extract::{Request, State};
use axum::http::header::{
    ACCEPT, AUTHORIZATION, CONTENT_TYPE, ORIGIN, RETRY_AFTER, WWW_AUTHENTICATE,
};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use config::Settings;
use db::Db;
use kernel::AppError;
use mcp::jsonrpc::{Message, RpcError, failure};
use mcp::{INITIALIZE, Session, TOOLS_CALL, VERSION_HEADER, header_version, parse, respond};
use serde_json::Value;

use crate::error_response::{ErrorDetail, ErrorResponse, mark_rendered, render_error};
use crate::session::bearer::{BearerRejection, bearer_token};
use crate::{AppState, RequestId};

pub const MCP_PATH: &str = "/mcp";
pub const JSON_MEDIA_TYPE: &str = "application/json";
pub const ANY_MEDIA_TYPE: &str = "*/*";
pub const UNSUPPORTED_VERSION: RpcError = RpcError {
    code: mcp::jsonrpc::INVALID_REQUEST,
    message: "Unsupported protocol version",
};

pub fn router() -> Router<AppState> {
    Router::new().route(MCP_PATH, post(handle))
}

fn media_type(value: &str) -> &str {
    value.split(';').next().unwrap_or_default().trim()
}

pub fn is_json(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| media_type(value).eq_ignore_ascii_case(JSON_MEDIA_TYPE))
}

pub fn accepts_json(headers: &HeaderMap) -> bool {
    headers
        .get_all(ACCEPT)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(media_type)
        .any(|range| range.eq_ignore_ascii_case(JSON_MEDIA_TYPE) || range == ANY_MEDIA_TYPE)
}

pub fn origin_allowed(headers: &HeaderMap, settings: &Settings) -> bool {
    let Some(origin) = headers.get(ORIGIN) else {
        return true;
    };
    origin.to_str().is_ok_and(|origin| {
        let public = settings
            .webauthn
            .as_ref()
            .map(|webauthn| webauthn.origin.as_str());
        public == Some(origin) || settings.mcp.allowed_origins.iter().any(|o| o == origin)
    })
}

pub fn protocol_version(headers: &HeaderMap) -> Option<&'static str> {
    match headers.get(VERSION_HEADER) {
        None => header_version(None),
        Some(value) => value
            .to_str()
            .ok()
            .and_then(|text| header_version(Some(text))),
    }
}

fn request_id(parts: &Parts) -> String {
    parts
        .extensions
        .get::<RequestId>()
        .map(|id| id.as_str().to_owned())
        .unwrap_or_default()
}

fn json(status: StatusCode, body: Value) -> Response {
    mark_rendered((status, Json(body)).into_response())
}

fn not_acceptable(request_id: &str) -> Response {
    let body = ErrorResponse {
        error: ErrorDetail {
            audit_id: None,
            code: crate::codes::NOT_ACCEPTABLE.to_string(),
            fields: None,
            message: "The response can only be application/json".into(),
            request_id: request_id.into(),
        },
    };
    mark_rendered((StatusCode::NOT_ACCEPTABLE, Json(body)).into_response())
}

fn too_many(retry_after: u64, request_id: &str) -> Response {
    let mut response = render_error(&AppError::RateLimited, request_id);
    response
        .headers_mut()
        .insert(RETRY_AFTER, HeaderValue::from(retry_after));
    response
}

fn message_id(message: &Message) -> Value {
    match message {
        Message::Request(request) => request.id.clone(),
        Message::Notification(_) => Value::Null,
    }
}

async fn limited(db: &Db, agent: &AgentPrincipal, limit: u32, rid: &str) -> Option<Response> {
    match hit(db, agent.grant_id, limit).await {
        Ok(RateDecision::Allowed) => None,
        Ok(RateDecision::Limited { retry_after }) => Some(too_many(retry_after, rid)),
        Err(error) => Some(render_error(&error, rid)),
    }
}

pub fn with_challenge(mut response: Response, settings: &Settings, invalid: bool) -> Response {
    let issuer = settings.oauth_issuer();
    if let Some(issuer) = issuer.filter(|_| response.status() == StatusCode::UNAUTHORIZED)
        && let Ok(value) = HeaderValue::from_str(&oauth::challenge(&issuer, invalid))
    {
        response.headers_mut().insert(WWW_AUTHENTICATE, value);
    }
    response
}

async fn authenticate(
    parts: &Parts,
    state: &AppState,
    rid: &str,
) -> Result<AgentPrincipal, Response> {
    let issuer = state.settings.oauth_issuer();
    let resource = issuer.as_ref().map(|issuer| issuer.resource.as_str());
    let error = match (bearer_token(&parts.headers), state.db.as_ref()) {
        (None, _) => AppError::Unauthenticated {
            code: AGENT_TOKEN_INVALID,
        },
        (Some(_), None) => AppError::Unavailable,
        (Some(token), Some(db)) => match resolve_at(db, &token, resource).await {
            Ok(principal) => return Ok(principal),
            Err(error) => error,
        },
    };
    let rejection = BearerRejection {
        error,
        request_id: rid.to_owned(),
    };
    let invalid = parts.headers.contains_key(AUTHORIZATION);
    Err(with_challenge(
        rejection.into_response(),
        &state.settings,
        invalid,
    ))
}

async fn handle(State(state): State<AppState>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let rid = request_id(&parts);
    let settings = &state.settings;
    if !origin_allowed(&parts.headers, settings) {
        return render_error(&AppError::Forbidden, &rid);
    }
    if !is_json(&parts.headers) {
        return render_error(&AppError::UnsupportedMediaType, &rid);
    }
    if !accepts_json(&parts.headers) {
        return not_acceptable(&rid);
    }
    let agent = match authenticate(&parts, &state, &rid).await {
        Ok(agent) => agent,
        Err(response) => return response,
    };
    let Some(db) = state.db.as_ref() else {
        return render_error(&AppError::Unavailable, &rid);
    };
    let Ok(bytes) = to_bytes(body, settings.body_limit_bytes).await else {
        return render_error(&AppError::PayloadTooLarge, &rid);
    };
    let message = match parse(&bytes) {
        Ok(message) => message,
        Err(rejection) => return json(StatusCode::BAD_REQUEST, rejection.to_json()),
    };
    if message.method() != INITIALIZE && protocol_version(&parts.headers).is_none() {
        let body = failure(&message_id(&message), UNSUPPORTED_VERSION);
        return json(StatusCode::BAD_REQUEST, body);
    }
    if let Message::Request(request) = &message
        && request.method == TOOLS_CALL
        && let Some(response) = limited(db, &agent, settings.mcp.calls_per_minute, &rid).await
    {
        return response;
    }
    let session = Session {
        db,
        principal: &agent,
        server_name: &state.identity.name,
    };
    match respond(&session, &message).await {
        Some(reply) => json(StatusCode::OK, reply),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderName;
    use config::WebauthnSettings;
    use serde_json::json;

    use super::*;

    fn headers(name: HeaderName, values: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(name.clone(), HeaderValue::from_str(value).unwrap());
        }
        headers
    }

    fn raw(name: HeaderName, bytes: &[u8]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(name, HeaderValue::from_bytes(bytes).unwrap());
        headers
    }

    fn settings(public: Option<&str>, listed: &[&str]) -> Settings {
        let mut settings = Settings::from_lookup(&|_| None).unwrap();
        settings.webauthn =
            public.map(|origin| WebauthnSettings::parse(origin, None, "Test App").unwrap());
        settings.mcp.allowed_origins = listed.iter().map(|o| o.to_string()).collect();
        settings
    }

    #[test]
    fn r6_the_body_must_be_json() {
        for value in [
            "application/json",
            "Application/JSON",
            "application/json; charset=utf-8",
        ] {
            assert!(is_json(&headers(CONTENT_TYPE, &[value])), "{value}");
        }
        let refused = [
            "text/plain",
            "application/jsonx",
            "application/x-json",
            "",
            "json",
        ];
        for value in refused {
            assert!(!is_json(&headers(CONTENT_TYPE, &[value])), "{value}");
        }
        assert!(!is_json(&HeaderMap::new()));
        assert!(!is_json(&raw(CONTENT_TYPE, b"application/json\xff")));
    }

    #[test]
    fn r6_the_client_must_accept_json() {
        let accepted = [
            "application/json",
            "*/*",
            "APPLICATION/JSON",
            "text/html, */*;q=0.1",
            "text/event-stream,application/json;q=0.9",
            " application/json ",
        ];
        for value in accepted {
            assert!(accepts_json(&headers(ACCEPT, &[value])), "{value}");
        }
        let refused = [
            "text/html",
            "text/event-stream",
            "application/*",
            "application/jsonx",
            "",
        ];
        for value in refused {
            assert!(!accepts_json(&headers(ACCEPT, &[value])), "{value}");
        }
        assert!(accepts_json(&headers(
            ACCEPT,
            &["text/html", "application/json"]
        )));
        assert!(!accepts_json(&HeaderMap::new()));
        assert!(!accepts_json(&raw(ACCEPT, b"application/json\xff")));
        assert_eq!(
            (JSON_MEDIA_TYPE, ANY_MEDIA_TYPE),
            ("application/json", "*/*")
        );
    }

    #[test]
    fn r6_a_present_origin_must_be_public_or_listed() {
        let both = settings(
            Some("https://app.example.com"),
            &["https://agent.example.com"],
        );
        let allowed = ["https://app.example.com", "https://agent.example.com"];
        for origin in allowed {
            assert!(
                origin_allowed(&headers(ORIGIN, &[origin]), &both),
                "{origin}"
            );
        }
        let refused = [
            "https://evil.example.net",
            "http://app.example.com",
            "https://app.example.com:8443",
            "https://APP.example.com",
            "null",
            "",
        ];
        for origin in refused {
            assert!(
                !origin_allowed(&headers(ORIGIN, &[origin]), &both),
                "{origin}"
            );
        }
        assert!(origin_allowed(&HeaderMap::new(), &both));
        assert!(!origin_allowed(
            &raw(ORIGIN, b"https://app.example.com\xff"),
            &both
        ));
        let none = settings(None, &[]);
        assert!(origin_allowed(&HeaderMap::new(), &none));
        assert!(!origin_allowed(
            &headers(ORIGIN, &["https://app.example.com"]),
            &none
        ));
        let listed = settings(None, &["https://agent.example.com"]);
        assert!(origin_allowed(
            &headers(ORIGIN, &["https://agent.example.com"]),
            &listed
        ));
        let public = settings(Some("https://app.example.com"), &[]);
        assert!(origin_allowed(
            &headers(ORIGIN, &["https://app.example.com"]),
            &public
        ));
        assert!(!origin_allowed(
            &headers(ORIGIN, &["https://agent.example.com"]),
            &public
        ));
    }

    #[test]
    fn r2_the_version_header_defaults_and_must_be_supported() {
        let version = HeaderName::from_static(VERSION_HEADER);
        assert_eq!(protocol_version(&HeaderMap::new()), Some("2025-03-26"));
        for known in ["2025-11-25", "2025-06-18", "2025-03-26"] {
            assert_eq!(
                protocol_version(&headers(version.clone(), &[known])),
                Some(known)
            );
        }
        assert_eq!(
            protocol_version(&headers(version.clone(), &["2024-11-05"])),
            None
        );
        assert_eq!(protocol_version(&raw(version, b"2025-11-25\xff")), None);
    }

    #[test]
    fn r6_unsupported_versions_and_notifications_have_their_replies() {
        assert_eq!(MCP_PATH, "/mcp");
        let expected = json!({ "code": -32600, "message": "Unsupported protocol version" });
        assert_eq!(UNSUPPORTED_VERSION.to_json(), expected);
        let request = parse(br#"{"jsonrpc":"2.0","id":"r","method":"ping"}"#).unwrap();
        assert_eq!(message_id(&request), json!("r"));
        let note = parse(br#"{"jsonrpc":"2.0","method":"ping"}"#).unwrap();
        assert_eq!(message_id(&note), Value::Null);
    }

    #[test]
    fn r5_limited_calls_render_429_with_retry_after() {
        let response = too_many(17, "req-1");
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(response.headers().get(RETRY_AFTER).unwrap(), "17");
        let refused = not_acceptable("req-2");
        assert_eq!(refused.status(), StatusCode::NOT_ACCEPTABLE);
    }
}
