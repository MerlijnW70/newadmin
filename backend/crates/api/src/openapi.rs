use ::documents::{DocumentKind, DocumentRelation, DocumentStatus, TierMode, Unit};
use ::inbox::InboxStatus;
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use importer::ImportBatch;
use kernel::{AppError, Locale, MembershipRole, TenantId, UserId};
use utoipa::openapi::security::{ApiKey, ApiKeyValue, Http, HttpAuthScheme, SecurityScheme};
use utoipa::openapi::{Info, InfoBuilder};
use utoipa::{Modify, OpenApi};

use crate::ApiError;
use crate::error_response::{ErrorDetail, ErrorResponse, FieldErrorBody};
use crate::routes::{
    account, account_mail, agents, ai, ai_chat, ai_quote, audit, auth, autonomy, bank, clients,
    contacts, documents, einvoice, health, imports, inbox, inbox_upload, issuing, mail, members,
    meta, mfa, numbering, oauth_consent, organization, outbox, passkeys, payments, pdf, peppol,
    proposals, reminders, rompslomp, rompslomp_xlsx, security,
};
use crate::session::csrf::CSRF_HEADER;

pub const OPENAPI_PATH: &str = "/api/v1/openapi.json";
pub const SESSION_COOKIE_SCHEME: &str = "session_cookie";
pub const CSRF_HEADER_SCHEME: &str = "csrf_header";
pub const AGENT_BEARER_SCHEME: &str = "agent_bearer";
pub const SESSION_COOKIE: &str = "session";
pub const TITLE: &str = "api";

const DESCRIPTION: &str = "Session requests carry the `session` cookie. In production the cookie \
     is called `__Host-session`. State-changing requests that need a session also send the CSRF \
     token in the `x-csrf-token` header. Agent requests carry an `agt_` token in the \
     `Authorization: Bearer` header instead of a cookie.";

struct SecuritySchemes;

impl Modify for SecuritySchemes {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            SESSION_COOKIE_SCHEME,
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new(SESSION_COOKIE))),
        );
        components.add_security_scheme(
            CSRF_HEADER_SCHEME,
            SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::new(CSRF_HEADER))),
        );
        components.add_security_scheme(
            AGENT_BEARER_SCHEME,
            SecurityScheme::Http(Http::new(HttpAuthScheme::Bearer)),
        );
    }
}

#[derive(OpenApi)]
#[openapi(
    paths(
        health::health,
        health::ready,
        meta::meta,
        auth::register,
        auth::login,
        auth::login_mfa,
        auth::logout,
        auth::session,
        auth::switch_organization,
        organization::rename,
        organization::set_default_locale,
        organization::profile,
        organization::update_profile,
        account::set_locale,
        account_mail::verify_email,
        account_mail::resend,
        account_mail::request_reset,
        account_mail::confirm_reset,
        security::change_password,
        security::list_sessions,
        security::revoke_session,
        security::revoke_others,
        security::list_devices,
        security::revoke_device,
        security::list_events,
        security::reauthenticate,
        mfa::mfa_status,
        mfa::start_totp,
        mfa::confirm_totp,
        mfa::disable_totp,
        mfa::regenerate_recovery_codes,
        passkeys::start_login,
        passkeys::finish_login,
        passkeys::start_registration,
        passkeys::finish_registration,
        passkeys::list_passkeys,
        passkeys::rename_passkey,
        passkeys::remove_passkey,
        passkeys::start_reauth,
        passkeys::finish_reauth,
        audit::list,
        audit::subject,
        audit::export,
        outbox::list_deliveries,
        outbox::retry_delivery,
        ai::list_tools,
        ai::status,
        ai::metrics,
        ai_chat::chat,
        ai_chat::reconcile,
        ai_quote::draft,
        ai_quote::check,
        proposals::list_proposals,
        proposals::create_proposal,
        proposals::get_proposal,
        proposals::update_proposal,
        proposals::apply,
        proposals::reject,
        proposals::acknowledge,
        autonomy::autonomy,
        autonomy::update_autonomy,
        members::members,
        members::invitations,
        members::invite,
        members::revoke,
        members::change_role,
        members::remove,
        members::accept,
        agents::list_agent_grants,
        agents::create_agent_grant,
        agents::revoke_agent_grant,
        agents::whoami,
        agents::agent_tools,
        clients::list_clients,
        clients::create_client,
        clients::get_client,
        clients::update_client,
        clients::archive_client,
        clients::restore_client,
        contacts::list_client_contacts,
        contacts::add_contact,
        contacts::update_contact,
        contacts::remove_contact,
        contacts::make_primary_contact,
        documents::list_documents,
        documents::create_document,
        documents::get_document,
        documents::update_header,
        documents::add_line,
        documents::update_line,
        documents::remove_line,
        documents::move_line,
        issuing::issue_invoice,
        issuing::send_quote,
        issuing::accept_quote,
        issuing::decline_quote,
        issuing::credit_invoice,
        issuing::convert_quote,
        payments::record_payment,
        payments::list_payments,
        payments::void_payment,
        payments::list_receivables,
        bank::import_statement,
        bank::list_statements,
        bank::list_transactions,
        bank::match_transaction,
        bank::ignore_transaction,
        bank::unmatch_transaction,
        bank::auto_match,
        einvoice::export_ubl,
        peppol::send_via_peppol,
        peppol::list_peppol,
        peppol::lookup_peppol,
        mail::document_mail_draft,
        mail::send_document_mail,
        mail::list_document_mail,
        reminders::reminder_policy,
        reminders::update_reminder_policy,
        reminders::list_payment_reminders,
        reminders::send_payment_reminder,
        reminders::dismiss_payment_reminder,
        reminders::list_document_reminders,
        inbox::list_inbox,
        inbox::get_inbox_document,
        inbox::inbox_raw,
        inbox::inbox_file,
        inbox::record_inbox_fields,
        inbox::extract_inbox_fields,
        inbox_upload::upload_inbox_document,
        pdf::export_pdf,
        numbering::numbering,
        numbering::update_series,
        numbering::set_next,
        imports::dry_run_import,
        imports::commit_import,
        imports::list_imports,
        rompslomp::dry_run_rompslomp,
        rompslomp::commit_rompslomp,
        rompslomp_xlsx::dry_run_xlsx,
        rompslomp_xlsx::commit_xlsx,
        oauth_consent::consent_request,
        oauth_consent::consent_decision,
    ),
    components(schemas(
        MembershipRole,
        Locale,
        Unit,
        TierMode,
        DocumentKind,
        DocumentStatus,
        DocumentRelation,
        InboxStatus,
        ImportBatch,
        TenantId,
        UserId,
        ErrorResponse,
        ErrorDetail,
        FieldErrorBody,
    )),
    modifiers(&SecuritySchemes),
)]
struct ApiDoc;

fn info() -> Info {
    InfoBuilder::new()
        .title(TITLE)
        .version(env!("CARGO_PKG_VERSION"))
        .description(Some(DESCRIPTION))
        .build()
}

pub fn openapi() -> utoipa::openapi::OpenApi {
    let mut document = ApiDoc::openapi();
    document.info = info();
    document
}

pub fn openapi_json() -> Result<String, serde_json::Error> {
    Ok(format!("{}\n", openapi().to_pretty_json()?))
}

pub async fn serve() -> Result<Response, ApiError> {
    let json = openapi_json().map_err(|error| AppError::Internal(error.to_string()))?;
    Ok(([(CONTENT_TYPE, "application/json")], json).into_response())
}
