use db::DbError;
use kernel::TenantId;
use serde_json::Value;
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::audit::SubjectType;

pub mod topics {
    pub const DOCUMENT_ISSUED: &str = "document.issued";
    pub const DOCUMENT_CREDITED: &str = "document.credited";
    pub const QUOTE_SENT: &str = "quote.sent";
    pub const QUOTE_ACCEPTED: &str = "quote.accepted";
    pub const QUOTE_CONVERTED: &str = "quote.converted";
    pub const PAYMENT_RECORDED: &str = "payment.recorded";
    pub const PAYMENT_VOIDED: &str = "payment.voided";
    pub const BANK_STATEMENT_IMPORTED: &str = "bank.statement_imported";
    pub const PROPOSAL_CREATED: &str = "proposal.created";
    pub const PEPPOL_TRANSMISSION_QUEUED: &str = "peppol.transmission_queued";
    pub const INBOX_DOCUMENT_RECEIVED: &str = "inbox.document_received";
    pub const INBOX_FIELDS_RECORDED: &str = "inbox.fields_recorded";
    pub const MAIL_QUEUED: &str = "mail.queued";
    pub const REMINDER_PREPARED: &str = "reminder.prepared";

    pub const ALL: [&str; 14] = [
        DOCUMENT_ISSUED,
        DOCUMENT_CREDITED,
        QUOTE_SENT,
        QUOTE_ACCEPTED,
        QUOTE_CONVERTED,
        PAYMENT_RECORDED,
        PAYMENT_VOIDED,
        BANK_STATEMENT_IMPORTED,
        PROPOSAL_CREATED,
        PEPPOL_TRANSMISSION_QUEUED,
        INBOX_DOCUMENT_RECEIVED,
        INBOX_FIELDS_RECORDED,
        MAIL_QUEUED,
        REMINDER_PREPARED,
    ];
}

#[derive(Debug, Clone, PartialEq)]
pub struct DomainEvent {
    pub topic: &'static str,
    pub subject: Option<(SubjectType, Uuid)>,
    pub payload: Value,
}

pub(crate) async fn queue(
    conn: &mut PgConnection,
    tenant: TenantId,
    audit_id: i64,
    events: &[DomainEvent],
) -> Result<(), DbError> {
    for event in events {
        sqlx::query(
            "INSERT INTO outbox_events (tenant_id, topic, subject_type, subject_id, payload, \
             audit_id) VALUES ($1, $2, $3, $4, $5::jsonb, $6)",
        )
        .bind(tenant.as_uuid())
        .bind(event.topic)
        .bind(event.subject.map(|(subject, _)| subject.as_str()))
        .bind(event.subject.map(|(_, id)| id))
        .bind(event.payload.to_string())
        .bind(audit_id)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::topics::*;

    #[test]
    fn topics_have_their_names() {
        assert_eq!(
            ALL,
            [
                "document.issued",
                "document.credited",
                "quote.sent",
                "quote.accepted",
                "quote.converted",
                "payment.recorded",
                "payment.voided",
                "bank.statement_imported",
                "proposal.created",
                "peppol.transmission_queued",
                "inbox.document_received",
                "inbox.fields_recorded",
                "mail.queued",
                "reminder.prepared",
            ]
        );
    }
}
