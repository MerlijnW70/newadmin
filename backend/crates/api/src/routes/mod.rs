pub mod account;
pub mod account_mail;
pub mod agents;
pub mod ai;
pub mod ai_chat;
pub mod ai_quote;
pub mod audit;
pub mod auth;
pub mod autonomy;
pub mod bank;
pub mod clients;
pub mod contacts;
pub mod documents;
pub mod einvoice;
pub mod health;
pub mod imports;
pub mod inbox;
pub mod inbox_upload;
pub mod issuing;
pub mod mail;
pub mod mcp;
pub mod members;
pub mod meta;
pub mod mfa;
pub mod numbering;
pub mod oauth;
pub mod oauth_consent;
pub mod organization;
pub mod outbox;
pub mod passkeys;
pub mod payments;
pub mod pdf;
pub mod peppol;
pub mod proposals;
pub mod reminders;
pub mod rompslomp;
pub mod rompslomp_xlsx;
pub mod security;

use axum::Router;
use axum::routing::get;
use config::Settings;

use crate::AppState;
use crate::openapi::{OPENAPI_PATH, serve};

pub fn router(settings: &Settings) -> Router<AppState> {
    let router = Router::new()
        .route("/health", get(health::health))
        .route("/ready", get(health::ready))
        .route("/api/v1/meta", get(meta::meta))
        .merge(auth::router())
        .merge(account::router())
        .merge(account_mail::router())
        .merge(security::router())
        .merge(mfa::router())
        .merge(passkeys::router())
        .merge(organization::router())
        .merge(audit::router())
        .merge(outbox::router())
        .merge(ai::router())
        .merge(proposals::router())
        .merge(autonomy::router())
        .merge(members::router())
        .merge(agents::router())
        .merge(clients::router())
        .merge(contacts::router())
        .merge(documents::router())
        .merge(einvoice::router())
        .merge(peppol::router())
        .merge(mail::router())
        .merge(reminders::router())
        .merge(inbox::router())
        .merge(pdf::router())
        .merge(issuing::router())
        .merge(payments::router())
        .merge(numbering::router())
        .merge(oauth_consent::router());
    if settings.is_production() {
        router
    } else {
        router.route(OPENAPI_PATH, get(serve))
    }
}
