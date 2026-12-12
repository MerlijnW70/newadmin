use commands::topics;
use db::{Db, DbError};
use documents::load_document;
use kernel::Code;
use kernel::{AppError, AppResult, TenantId};
use outbox::{Handler, HandlerError, HandlerFuture, OutboxEvent};
use serde_json::Value;
use sqlx::types::Uuid;

use crate::access_point::{ApError, BILLING_PROCESS, Envelope, Reachability, SharedAccessPoint};
use crate::participant::ParticipantId;
use crate::send::sender_of;
use crate::transmissions::{FAILED, NOT_REGISTERED, QUEUED, SENT};

pub const HANDLER: &str = "peppol.sender";
pub const NOT_REGISTERED_CODE: Code = Code::new("peppol_not_registered");
pub const DOCUMENT_TYPE_UNSUPPORTED: Code = Code::new("peppol_document_type_unsupported");
pub const PAYLOAD_INVALID: Code = Code::new("peppol_payload_invalid");

pub struct PeppolSender {
    db: Db,
    access_point: SharedAccessPoint,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub status: &'static str,
    pub error_code: Option<Code>,
    pub message_id: Option<String>,
}

type Claimed = (Uuid, String, String, String, String, i32);

fn ended(status: &'static str, code: Code) -> Outcome {
    Outcome {
        status,
        error_code: Some(code),
        message_id: None,
    }
}

fn failure(error: ApError) -> Outcome {
    match error {
        ApError::Retryable(code) => ended(QUEUED, code),
        ApError::Permanent(code) => ended(FAILED, code),
    }
}

fn retryable(error: AppError) -> HandlerError {
    HandlerError::Retryable(error.to_string())
}

pub fn transmission_of(payload: &Value) -> Option<Uuid> {
    let text = payload.get("transmission_id")?.as_str()?;
    Uuid::parse_str(text).ok()
}

impl PeppolSender {
    pub fn new(db: Db, access_point: SharedAccessPoint) -> PeppolSender {
        PeppolSender { db, access_point }
    }

    async fn claim(&self, tenant: TenantId, id: Uuid) -> AppResult<Option<(i32, Envelope)>> {
        let mut tx = self.db.tenant_tx(tenant).await?;
        let claimed: Option<Claimed> = sqlx::query_as(
            "UPDATE peppol_transmissions SET attempts = attempts + 1, updated_at = now() \
             WHERE id = $1 AND status = 'queued' RETURNING document_id, receiver_scheme, \
             receiver_value, document_type, ubl, attempts",
        )
        .bind(id)
        .fetch_optional(tx.conn())
        .await
        .map_err(DbError::from)?;
        let Some((document_id, scheme, value, document_type, ubl, attempts)) = claimed else {
            return Ok(None);
        };
        let document = load_document(tx.conn(), document_id).await?;
        let envelope = Envelope {
            transmission_id: id,
            sender: sender_of(&document)?,
            receiver: ParticipantId::new(&scheme, &value)?,
            document_type,
            process: BILLING_PROCESS.to_string(),
            ubl,
        };
        tx.commit().await?;
        Ok(Some((attempts, envelope)))
    }

    pub async fn attempt(&self, envelope: &Envelope) -> Outcome {
        let document_types = match self.access_point.lookup(&envelope.receiver).await {
            Err(error) => return failure(error),
            Ok(Reachability::NotRegistered) => return ended(NOT_REGISTERED, NOT_REGISTERED_CODE),
            Ok(Reachability::Reachable { document_types }) => document_types,
        };
        if !document_types.contains(&envelope.document_type) {
            return ended(FAILED, DOCUMENT_TYPE_UNSUPPORTED);
        }
        match self.access_point.send(envelope).await {
            Ok(receipt) => Outcome {
                status: SENT,
                error_code: None,
                message_id: Some(receipt.message_id),
            },
            Err(error) => failure(error),
        }
    }

    async fn record(
        &self,
        tenant: TenantId,
        id: Uuid,
        attempt: i32,
        outcome: &Outcome,
    ) -> AppResult<()> {
        let mut tx = self.db.tenant_tx(tenant).await?;
        sqlx::query(
            "UPDATE peppol_transmissions SET status = $2, error_code = $3, message_id = $4, \
             sent_at = CASE WHEN $2 = 'sent' THEN now() END, updated_at = now() \
             WHERE id = $1 AND status = 'queued'",
        )
        .bind(id)
        .bind(outcome.status)
        .bind(outcome.error_code.map(Code::as_str))
        .bind(&outcome.message_id)
        .execute(tx.conn())
        .await
        .map_err(DbError::from)?;
        sqlx::query(
            "INSERT INTO peppol_transmission_events (tenant_id, transmission_id, attempt, \
             from_status, to_status, error_code) VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(tenant.as_uuid())
        .bind(id)
        .bind(attempt)
        .bind(QUEUED)
        .bind(outcome.status)
        .bind(outcome.error_code.map(Code::as_str))
        .execute(tx.conn())
        .await
        .map_err(DbError::from)?;
        tx.commit().await?;
        Ok(())
    }

    async fn run(&self, event: &OutboxEvent) -> Result<(), HandlerError> {
        let id = transmission_of(&event.payload)
            .ok_or_else(|| HandlerError::Permanent(PAYLOAD_INVALID.to_string()))?;
        let claimed = self.claim(event.tenant, id).await.map_err(retryable)?;
        let Some((attempt, envelope)) = claimed else {
            return Ok(());
        };
        let outcome = self.attempt(&envelope).await;
        self.record(event.tenant, id, attempt, &outcome)
            .await
            .map_err(retryable)?;
        match (outcome.status, outcome.error_code) {
            (QUEUED, Some(code)) => Err(HandlerError::Retryable(code.to_string())),
            _ => Ok(()),
        }
    }
}

impl Handler for PeppolSender {
    fn name(&self) -> &'static str {
        HANDLER
    }

    fn topics(&self) -> &'static [&'static str] {
        &[topics::PEPPOL_TRANSMISSION_QUEUED]
    }

    fn handle<'a>(&'a self, event: &'a OutboxEvent) -> HandlerFuture<'a> {
        Box::pin(self.run(event))
    }
}
