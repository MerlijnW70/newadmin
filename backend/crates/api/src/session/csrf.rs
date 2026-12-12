use auth::verify_csrf;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use kernel::AppError;
use oauth::metadata::{REGISTER_PATH as OAUTH_REGISTER_PATH, REVOKE_PATH, TOKEN_PATH};

use crate::codes;
use crate::routes::account_mail::{RESET_CONFIRM_PATH, RESET_PATH, VERIFY_EMAIL_PATH};
use crate::routes::auth::{LOGIN_MFA_PATH, LOGIN_PATH, REGISTER_PATH};
use crate::routes::mcp::MCP_PATH;
use crate::routes::passkeys::{LOGIN_FINISH_PATH, LOGIN_START_PATH};
use crate::session::cookies::{read_cookie, session_name};
use crate::session::extract::current_session;
use crate::{ApiError, AppState};

pub const CSRF_HEADER: &str = "x-csrf-token";

const CSRF_FAILED: AppError = AppError::Denied {
    code: codes::CSRF_FAILED,
};

fn is_exempt(request: &Request, state: &AppState) -> bool {
    matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    ) || [
        REGISTER_PATH,
        LOGIN_PATH,
        LOGIN_MFA_PATH,
        LOGIN_START_PATH,
        LOGIN_FINISH_PATH,
        VERIFY_EMAIL_PATH,
        RESET_PATH,
        RESET_CONFIRM_PATH,
        MCP_PATH,
        OAUTH_REGISTER_PATH,
        TOKEN_PATH,
        REVOKE_PATH,
    ]
    .contains(&request.uri().path())
        || read_cookie(request.headers(), session_name(&state.settings)).is_none()
}

async fn check(headers: &HeaderMap, state: &AppState) -> Result<(), AppError> {
    let session = current_session(headers, state).await?.ok_or(CSRF_FAILED)?;
    let header = headers
        .get(CSRF_HEADER)
        .and_then(|value| value.to_str().ok())
        .ok_or(CSRF_FAILED)?;
    if verify_csrf(&session.info, header) {
        Ok(())
    } else {
        Err(CSRF_FAILED)
    }
}

pub async fn require_csrf(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if is_exempt(&request, &state) {
        return next.run(request).await;
    }
    match check(request.headers(), &state).await {
        Ok(()) => next.run(request).await,
        Err(error) => ApiError(error).into_response(),
    }
}
