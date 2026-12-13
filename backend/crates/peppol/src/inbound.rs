use db::{Db, DbError};
use inbox::store::{PEPPOL, sha256};
use inbox::upload::read_blocking;
use inbox::{Arrival, NewInboxDocument, ReadDocument, ReadFailure, check, receive};
use kernel::Code;
use kernel::{AppError, TenantId};
use sqlx::types::Uuid;

use crate::access_point::{AccessPoint, ApError, InboundMessage};
use crate::routing::{Route, UNREADABLE, record_unroutable, route};

pub const STORED: &str = "stored";
pub const DUPLICATE: &str = "duplicate";
pub const DEFERRED: &str = "deferred";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Stored { tenant: TenantId, inbox_id: Uuid },
    Duplicate { tenant: TenantId },
    Unroutable(Code),
    Deferred,
}

impl Outcome {
    pub fn label(&self) -> &'static str {
        match self {
            Outcome::Stored { .. } => STORED,
            Outcome::Duplicate { .. } => DUPLICATE,
            Outcome::Unroutable(reason) => reason.as_str(),
            Outcome::Deferred => DEFERRED,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handled {
    pub message_id: String,
    pub outcome: Outcome,
    pub acked: bool,
}

async fn unroutable(
    db: &Db,
    message: &InboundMessage,
    receiver: Option<&inbox::Endpoint>,
    reason: Code,
) -> Result<Outcome, DbError> {
    let mut tx = db.system_tx().await?;
    let digest = sha256(&message.ubl);
    record_unroutable(tx.conn(), &message.message_id, receiver, reason, &digest).await?;
    tx.commit().await?;
    Ok(Outcome::Unroutable(reason))
}

fn arrival(read: &Result<ReadDocument, ReadFailure>) -> Arrival<'_> {
    match read {
        Ok(document) => Arrival::Read {
            document,
            failures: check(document),
        },
        Err(failure) => Arrival::Invalid {
            code: failure.error.code,
        },
    }
}

pub async fn handle(db: &Db, message: &InboundMessage) -> Result<Outcome, AppError> {
    let read = read_blocking(message.ubl.clone()).await?;
    let endpoint = match &read {
        Ok(document) => Some(document.customer_endpoint.clone()),
        Err(failure) => failure.customer_endpoint.clone(),
    };
    let Some(endpoint) = endpoint else {
        return Ok(unroutable(db, message, None, UNREADABLE).await?);
    };
    let mut tx = db.system_tx().await?;
    let routed = route(tx.conn(), &endpoint).await?;
    tx.commit().await?;
    let tenant = match routed {
        Route::Tenant(tenant) => tenant,
        Route::Unroutable(reason) => {
            return Ok(unroutable(db, message, Some(&endpoint), reason).await?);
        }
    };
    let new = NewInboxDocument {
        source: PEPPOL,
        external_id: &message.message_id,
        raw: &message.ubl,
        arrival: arrival(&read),
    };
    Ok(match receive(db, tenant, &new).await? {
        Some(inbox_id) => Outcome::Stored { tenant, inbox_id },
        None => Outcome::Duplicate { tenant },
    })
}

async fn settle(db: &Db, access_point: &dyn AccessPoint, message: &InboundMessage) -> Handled {
    let message_id = message.message_id.clone();
    let outcome = match handle(db, message).await {
        Ok(outcome) => outcome,
        Err(error) => {
            tracing::error!(message_id = %message_id, error = %error, "peppol inbound deferred");
            Outcome::Deferred
        }
    };
    let acked = outcome != Outcome::Deferred && access_point.ack(&message_id).await.is_ok();
    tracing::info!(
        message_id = %message_id,
        outcome = outcome.label(),
        acked,
        "peppol inbound message"
    );
    Handled {
        message_id,
        outcome,
        acked,
    }
}

pub async fn poll_once(
    db: &Db,
    access_point: &dyn AccessPoint,
    limit: usize,
) -> Result<Vec<Handled>, ApError> {
    let messages = access_point.fetch_inbound(limit).await?;
    let mut handled = Vec::with_capacity(messages.len());
    for message in &messages {
        handled.push(settle(db, access_point, message).await);
    }
    Ok(handled)
}
