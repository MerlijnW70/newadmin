use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use config::PeppolSettings;
use kernel::Code;
use sqlx::types::Uuid;

use crate::file_ap::FileAccessPoint;
use crate::participant::ParticipantId;

pub const INVOICE_DOCUMENT_TYPE: &str = "urn:oasis:names:specification:ubl:schema:xsd:Invoice-2::Invoice##urn:cen.eu:en16931:2017#compliant#urn:fdc:peppol.eu:2017:poacc:billing:3.0::2.1";
pub const CREDIT_NOTE_DOCUMENT_TYPE: &str = "urn:oasis:names:specification:ubl:schema:xsd:CreditNote-2::CreditNote##urn:cen.eu:en16931:2017#compliant#urn:fdc:peppol.eu:2017:poacc:billing:3.0::2.1";
pub const BILLING_PROCESS: &str = "urn:fdc:peppol.eu:2017:poacc:billing:01:1.0";
pub const DISABLED: Code = Code::new("peppol_disabled");

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reachability {
    Reachable { document_types: Vec<String> },
    NotRegistered,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Envelope {
    pub transmission_id: Uuid,
    pub sender: ParticipantId,
    pub receiver: ParticipantId,
    pub document_type: String,
    pub process: String,
    pub ubl: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub message_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboundMessage {
    pub message_id: String,
    pub ubl: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApError {
    Retryable(Code),
    Permanent(Code),
}

pub type ApFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, ApError>> + Send + 'a>>;

pub trait AccessPoint: Send + Sync {
    fn lookup<'a>(&'a self, participant: &'a ParticipantId) -> ApFuture<'a, Reachability>;
    fn send<'a>(&'a self, envelope: &'a Envelope) -> ApFuture<'a, Receipt>;
    fn fetch_inbound(&self, limit: usize) -> ApFuture<'_, Vec<InboundMessage>>;
    fn ack<'a>(&'a self, message_id: &'a str) -> ApFuture<'a, ()>;
}

pub type SharedAccessPoint = Arc<dyn AccessPoint>;

pub fn both_document_types() -> Vec<String> {
    vec![
        INVOICE_DOCUMENT_TYPE.to_string(),
        CREDIT_NOTE_DOCUMENT_TYPE.to_string(),
    ]
}

pub fn document_type(credit: bool) -> &'static str {
    if credit {
        CREDIT_NOTE_DOCUMENT_TYPE
    } else {
        INVOICE_DOCUMENT_TYPE
    }
}

pub struct DisabledAccessPoint;

fn disabled<'a, T: 'a>() -> ApFuture<'a, T> {
    Box::pin(async { Err(ApError::Permanent(DISABLED)) })
}

impl AccessPoint for DisabledAccessPoint {
    fn lookup<'a>(&'a self, _participant: &'a ParticipantId) -> ApFuture<'a, Reachability> {
        disabled()
    }

    fn send<'a>(&'a self, _envelope: &'a Envelope) -> ApFuture<'a, Receipt> {
        disabled()
    }

    fn fetch_inbound(&self, _limit: usize) -> ApFuture<'_, Vec<InboundMessage>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn ack<'a>(&'a self, _message_id: &'a str) -> ApFuture<'a, ()> {
        disabled()
    }
}

pub fn access_point(settings: &PeppolSettings) -> SharedAccessPoint {
    match settings {
        PeppolSettings::Disabled => Arc::new(DisabledAccessPoint),
        PeppolSettings::File(dir) => Arc::new(FileAccessPoint::new(dir.clone())),
    }
}
