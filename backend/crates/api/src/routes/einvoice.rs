use axum::Router;
use axum::extract::State;
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use commands::PERMISSION_DENIED;
use einvoice::{UblFile, to_ubl};
use kernel::{AppError, MembershipRole, Permission, role_allows};

use crate::error_response::ErrorResponse;
use crate::extract::ApiPath;
use crate::routes::members::path_id;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const UBL_PATH: &str = "/api/v1/documents/{id}/ubl";
pub const XML_CONTENT_TYPE: &str = "application/xml; charset=utf-8";
pub const BUYER_REFERENCE_FALLBACK: HeaderName =
    HeaderName::from_static("x-buyer-reference-fallback");
pub const PEPPOL_ENDPOINT_MISSING: HeaderName =
    HeaderName::from_static("x-peppol-endpoint-missing");

pub fn router() -> Router<AppState> {
    Router::new().route(UBL_PATH, get(export_ubl))
}

pub fn allowed(role: MembershipRole, permission: Permission) -> Result<(), AppError> {
    if role_allows(role, permission) {
        Ok(())
    } else {
        Err(AppError::Denied {
            code: PERMISSION_DENIED,
        })
    }
}

pub fn headers(file: &UblFile) -> Result<HeaderMap, AppError> {
    let disposition = format!("attachment; filename=\"{}\"", file.file_name);
    let disposition = HeaderValue::from_str(&disposition)
        .map_err(|error| AppError::Internal(error.to_string()))?;
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(XML_CONTENT_TYPE));
    headers.insert(CONTENT_DISPOSITION, disposition);
    let flag = HeaderValue::from_static("true");
    if file.used_buyer_reference_fallback {
        headers.insert(BUYER_REFERENCE_FALLBACK, flag.clone());
    }
    if file.peppol_endpoint_missing {
        headers.insert(PEPPOL_ENDPOINT_MISSING, flag);
    }
    Ok(headers)
}

#[utoipa::path(
    get,
    path = UBL_PATH,
    tag = "documents",
    params(("id" = Uuid, Path, description = "Document id")),
    responses(
        (
            status = 200,
            description = "The issued invoice or credit note as UBL 2.1 XML (EN 16931, Peppol BIS Billing 3.0)",
            content_type = "application/xml",
            body = String,
            headers(
                ("content-disposition" = String, description = "attachment; filename=\"<number>.xml\""),
                ("x-buyer-reference-fallback" = String, description = "true when the document number stands in for the buyer reference"),
                ("x-peppol-endpoint-missing" = String, description = "true when the buyer has no KvK or VAT number"),
            ),
        ),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn export_ubl(
    State(state): State<AppState>,
    current: CurrentTenant,
    ApiPath(id): ApiPath<String>,
) -> Result<Response, ApiError> {
    let id = path_id(&id)?;
    allowed(current.role, Permission::DocumentsRead)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let document = documents::get_document(db, current.tenant, id).await?;
    let file = to_ubl(&document)?;
    let headers = headers(&file)?;
    Ok((headers, file.xml).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(fallback: bool, missing: bool) -> UblFile {
        UblFile {
            xml: "<x/>".into(),
            file_name: "F_1.xml".into(),
            used_buyer_reference_fallback: fallback,
            peppol_endpoint_missing: missing,
        }
    }

    #[test]
    fn only_roles_with_the_permission_pass() {
        assert_eq!(
            allowed(MembershipRole::ReadOnly, Permission::DocumentsRead),
            Ok(())
        );
        let denied = allowed(MembershipRole::ReadOnly, Permission::DocumentsWrite);
        assert_eq!(denied.unwrap_err().code(), "permission_denied");
    }

    #[test]
    fn headers_name_the_file_and_flag_what_applies() {
        let plain = headers(&file(false, false)).unwrap();
        assert_eq!(plain[CONTENT_TYPE], "application/xml; charset=utf-8");
        assert_eq!(
            plain[CONTENT_DISPOSITION],
            "attachment; filename=\"F_1.xml\""
        );
        assert_eq!(plain.len(), 2);
        let flagged = headers(&file(true, true)).unwrap();
        assert_eq!(flagged["x-buyer-reference-fallback"], "true");
        assert_eq!(flagged["x-peppol-endpoint-missing"], "true");
        assert_eq!(flagged.len(), 4);
        assert!(
            !headers(&file(false, true))
                .unwrap()
                .contains_key("x-buyer-reference-fallback")
        );
        assert!(
            !headers(&file(true, false))
                .unwrap()
                .contains_key("x-peppol-endpoint-missing")
        );
        let mut broken = file(false, false);
        broken.file_name = "a\nb".into();
        assert_eq!(headers(&broken).unwrap_err().code(), "internal");
    }
}
