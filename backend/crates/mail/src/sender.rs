use commands::topics;
use db::{Db, DbError};
use documents::load_document;
use invoicing::snapshot::parties_for;
use kernel::Code;
use kernel::{AppError, AppResult, TenantId};
use outbox::{Handler, HandlerError, HandlerFuture, OutboxEvent};
use serde_json::Value;
use sqlx::types::Uuid;

use crate::query::{FAILED, QUEUED, SENT};
use mail_transport::mailer::{Attachment, MailError, Mailbox, OutgoingMail, SharedMailer};

pub const HANDLER: &str = "mail.sender";
pub const PAYLOAD_INVALID: Code = Code::new("mail_payload_invalid");

pub struct MailSender {
    db: Db,
    mailer: SharedMailer,
    from: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub status: &'static str,
    pub error_code: Option<Code>,
    pub message_id: Option<String>,
}

type Claimed = (
    Uuid,
    Vec<String>,
    Vec<String>,
    Option<String>,
    String,
    String,
    i32,
);

pub fn failure(error: MailError) -> Outcome {
    let (status, code) = match error {
        MailError::Retryable(code) => (QUEUED, code),
        MailError::Permanent(code) => (FAILED, code),
    };
    Outcome {
        status,
        error_code: Some(code),
        message_id: None,
    }
}

fn retryable(error: AppError) -> HandlerError {
    HandlerError::Retryable(error.to_string())
}

pub fn mail_of(payload: &Value) -> Option<Uuid> {
    let text = payload.get("mail_id")?.as_str()?;
    Uuid::parse_str(text).ok()
}

impl MailSender {
    pub fn new(db: Db, mailer: SharedMailer, from: String) -> MailSender {
        MailSender { db, mailer, from }
    }

    async fn claim(&self, tenant: TenantId, id: Uuid) -> AppResult<Option<(i32, OutgoingMail)>> {
        let mut tx = self.db.tenant_tx(tenant).await?;
        let claimed: Option<Claimed> = sqlx::query_as(
            "UPDATE mail_messages SET attempts = attempts + 1 \
             WHERE id = $1 AND status = 'queued' RETURNING document_id, to_addresses, \
             cc_addresses, reply_to, subject, body, attempts",
        )
        .bind(id)
        .fetch_optional(tx.conn())
        .await
        .map_err(DbError::from)?;
        let Some((document_id, to, cc, reply_to, subject, text_body, attempts)) = claimed else {
            return Ok(None);
        };
        let rows: Vec<(String, String, Vec<u8>)> = sqlx::query_as(
            "SELECT file_name, content_type, bytes FROM mail_attachments \
             WHERE mail_id = $1 ORDER BY content_type, file_name",
        )
        .bind(id)
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
        let document = load_document(tx.conn(), document_id).await?;
        let (seller, _) = parties_for(tx.conn(), &document).await?;
        tx.commit().await?;
        let attachments = rows
            .into_iter()
            .map(|(file_name, content_type, bytes)| Attachment {
                file_name,
                content_type,
                bytes,
            })
            .collect();
        let mail = OutgoingMail {
            id,
            from: Mailbox::named(&seller.legal_name, &self.from),
            reply_to: reply_to.as_deref().map(Mailbox::address),
            to,
            cc,
            subject,
            text_body,
            attachments,
        };
        Ok(Some((attempts, mail)))
    }

    pub async fn attempt(&self, mail: &OutgoingMail) -> Outcome {
        match self.mailer.send(mail).await {
            Ok(delivered) => Outcome {
                status: SENT,
                error_code: None,
                message_id: Some(delivered.message_id),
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
            "UPDATE mail_messages SET status = $2, error_code = $3, message_id = $4, \
             sent_at = CASE WHEN $2 = 'sent' THEN now() END \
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
            "INSERT INTO mail_events (tenant_id, mail_id, attempt, from_status, to_status, \
             error_code) VALUES ($1, $2, $3, $4, $5, $6)",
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
        let id = mail_of(&event.payload)
            .ok_or_else(|| HandlerError::Permanent(PAYLOAD_INVALID.to_string()))?;
        let claimed = self.claim(event.tenant, id).await.map_err(retryable)?;
        let Some((attempt, mail)) = claimed else {
            return Ok(());
        };
        let outcome = self.attempt(&mail).await;
        tracing::info!(mail_id = %id, outcome = outcome.status, "mail attempt");
        self.record(event.tenant, id, attempt, &outcome)
            .await
            .map_err(retryable)?;
        match (outcome.status, outcome.error_code) {
            (QUEUED, Some(code)) => Err(HandlerError::Retryable(code.to_string())),
            _ => Ok(()),
        }
    }
}

impl Handler for MailSender {
    fn name(&self) -> &'static str {
        HANDLER
    }

    fn topics(&self) -> &'static [&'static str] {
        &[topics::MAIL_QUEUED]
    }

    fn handle<'a>(&'a self, event: &'a OutboxEvent) -> HandlerFuture<'a> {
        Box::pin(self.run(event))
    }
}
