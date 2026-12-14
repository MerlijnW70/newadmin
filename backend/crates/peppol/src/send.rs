use commands::{Command, CommandCtx, DomainEvent, SubjectType, after_state, topics};
use db::DbError;
use documents::{Document, DocumentKind, load_document};
use einvoice::parties::participant_for;
use einvoice::{inconsistent, to_ubl};
use kernel::Code;
use kernel::{AppError, AppResult, Permission};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::access_point::document_type;
use crate::participant::ParticipantId;
use crate::transmissions::{COLUMNS, QUEUED, Transmission};

pub const RECEIVER_MISSING: Code = Code::new("peppol_receiver_missing");
pub const SENDER_INVALID: Code = Code::new("peppol_sender_invalid");
pub const ALREADY_SENT: Code = Code::new("peppol_already_sent");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SendViaPeppol {
    pub document_id: Uuid,
}

fn refused(code: Code, message: &str) -> AppError {
    AppError::Conflict {
        code,
        message: message.into(),
    }
}

pub fn sender_of(document: &Document) -> AppResult<ParticipantId> {
    let seller = document
        .seller
        .as_ref()
        .ok_or_else(|| inconsistent("seller"))?;
    let coc = seller.coc_number.as_deref();
    let (scheme, value) =
        participant_for(coc, seller.vat_number.as_deref()).ok_or_else(|| inconsistent("seller"))?;
    ParticipantId::new(scheme, value).map_err(|_| {
        let message = "The seller's KvK or VAT number is not a valid Peppol identifier";
        refused(SENDER_INVALID, message)
    })
}

fn receiver_of(document: &Document) -> AppResult<ParticipantId> {
    let buyer = document
        .buyer
        .as_ref()
        .ok_or_else(|| inconsistent("buyer"))?;
    let coc = buyer.coc_number.as_deref();
    let (scheme, value) =
        participant_for(coc, buyer.vat_number.as_deref()).ok_or_else(|| inconsistent("buyer"))?;
    Ok(ParticipantId::new(scheme, value)?)
}

fn unique(error: sqlx::Error) -> AppError {
    match DbError::from(error) {
        DbError::UniqueViolation(_) => {
            let message = "This document already has a Peppol transmission that is queued or sent";
            refused(ALREADY_SENT, message)
        }
        other => other.into(),
    }
}

impl Command for SendViaPeppol {
    const NAME: &'static str = "peppol.send";
    const PERMISSION: Permission = Permission::InvoicesIssue;
    type Output = Transmission;

    fn audit_output(output: &Transmission) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Transmission) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Document, output.document_id))
    }

    fn events(output: &Transmission) -> Vec<DomainEvent> {
        vec![DomainEvent {
            topic: topics::PEPPOL_TRANSMISSION_QUEUED,
            subject: Some((SubjectType::Document, output.document_id)),
            payload: json!({ "transmission_id": output.id }),
        }]
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Transmission> {
        let tenant = ctx.tenant();
        let conn = ctx.conn();
        let document = load_document(&mut *conn, self.document_id).await?;
        let ubl = to_ubl(&document)?;
        if ubl.peppol_endpoint_missing {
            let message = "The client needs a KvK or VAT number to receive via Peppol";
            return Err(refused(RECEIVER_MISSING, message));
        }
        sender_of(&document)?;
        let receiver = receiver_of(&document)?;
        let kind = document_type(document.kind == DocumentKind::CreditNote);
        let digest = Sha256::digest(ubl.xml.as_bytes()).to_vec();
        let sql = format!(
            "INSERT INTO peppol_transmissions (tenant_id, document_id, receiver_scheme, \
             receiver_value, document_type, ubl_sha256, ubl, status) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING {}",
            *COLUMNS
        );
        sqlx::query_as(&sql)
            .bind(tenant.as_uuid())
            .bind(document.id)
            .bind(receiver.scheme())
            .bind(receiver.value())
            .bind(kind)
            .bind(digest)
            .bind(&ubl.xml)
            .bind(QUEUED)
            .fetch_one(conn)
            .await
            .map_err(unique)
    }
}
