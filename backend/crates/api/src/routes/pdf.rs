use axum::Router;
use axum::extract::{Path, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use db::Db;
use documents::Document;
use documents::header::DRAFT;
use invoicing::snapshot::{buyer, load_client, seller};
use kernel::{AppError, AppResult, Permission, TenantId};
use pdf::{Parties, PdfFile, PdfTheme, document_pdf};
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::error_response::ErrorResponse;
use crate::routes::einvoice::allowed;
use crate::routes::members::path_id;
use crate::session::CurrentTenant;
use crate::{ApiError, AppState};

pub const PDF_PATH: &str = "/api/v1/documents/{id}/pdf";
pub const PDF_CONTENT_TYPE: &str = "application/pdf";
pub const TEXT_SUBSTITUTED: HeaderName = HeaderName::from_static("x-pdf-text-substituted");

#[derive(ToSchema)]
#[schema(value_type = String, format = Binary)]
pub struct PdfBytes(pub Vec<u8>);

pub fn router() -> Router<AppState> {
    Router::new().route(PDF_PATH, get(export_pdf))
}

pub fn snapshots(document: &Document) -> Option<Parties> {
    if document.status == DRAFT {
        return None;
    }
    Some(Parties {
        seller: document.seller.clone()?,
        buyer: document.buyer.clone()?,
    })
}

pub fn headers(file: &PdfFile) -> Result<HeaderMap, AppError> {
    let disposition = format!("attachment; filename=\"{}\"", file.file_name);
    let disposition = HeaderValue::from_str(&disposition)
        .map_err(|error| AppError::Internal(error.to_string()))?;
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(PDF_CONTENT_TYPE));
    headers.insert(CONTENT_DISPOSITION, disposition);
    if file.text_substituted {
        headers.insert(TEXT_SUBSTITUTED, HeaderValue::from_static("true"));
    }
    Ok(headers)
}

async fn load(db: &Db, tenant: TenantId, id: Uuid) -> AppResult<(Document, Parties)> {
    let mut tx = db.tenant_tx(tenant).await?;
    let document = documents::load_document(tx.conn(), id).await?;
    let parties = match snapshots(&document) {
        Some(parties) => parties,
        None => {
            let profile = org::load_profile(tx.conn()).await?;
            let client = load_client(tx.conn(), document.client_id).await?;
            Parties {
                seller: seller(&profile),
                buyer: buyer(&client),
            }
        }
    };
    tx.commit().await?;
    Ok((document, parties))
}

#[utoipa::path(
    get,
    path = PDF_PATH,
    tag = "documents",
    params(("id" = Uuid, Path, description = "Document id")),
    responses(
        (
            status = 200,
            description = "The invoice, credit note or quote as a PDF in the document's language; drafts carry a draft mark",
            content_type = "application/pdf",
            body = inline(PdfBytes),
            headers(
                ("content-disposition" = String, description = "attachment; filename=\"<number>.pdf\", or concept-<id8>.pdf / draft-<id8>.pdf for drafts"),
                ("x-pdf-text-substituted" = String, description = "true when characters outside WinAnsi were replaced"),
            ),
        ),
        (status = "default", description = "Error", body = ErrorResponse),
    ),
    security(("session_cookie" = [])),
)]
async fn export_pdf(
    State(state): State<AppState>,
    current: CurrentTenant,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let id = path_id(&id)?;
    allowed(current.role, Permission::DocumentsRead)?;
    let db = state.db.as_ref().ok_or(AppError::Unavailable)?;
    let (document, parties) = load(db, current.tenant, id).await?;
    let theme = PdfTheme::default();
    let file = document_pdf(&document, &parties, document.locale, &theme)?;
    let headers = headers(&file)?;
    Ok((headers, file.bytes).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(substituted: bool) -> PdfFile {
        PdfFile {
            bytes: b"%PDF-".to_vec(),
            file_name: "F_1.pdf".into(),
            text_substituted: substituted,
        }
    }

    #[test]
    fn headers_name_the_file_and_flag_substitution() {
        let plain = headers(&file(false)).unwrap();
        assert_eq!(plain[CONTENT_TYPE], "application/pdf");
        assert_eq!(
            plain[CONTENT_DISPOSITION],
            "attachment; filename=\"F_1.pdf\""
        );
        assert_eq!(plain.len(), 2);
        let flagged = headers(&file(true)).unwrap();
        assert_eq!(flagged["x-pdf-text-substituted"], "true");
        assert_eq!(flagged.len(), 3);
        let mut broken = file(false);
        broken.file_name = "a\nb".into();
        assert_eq!(headers(&broken).unwrap_err().code(), "internal");
    }
}
