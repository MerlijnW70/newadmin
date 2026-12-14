use std::time::Duration;

use einvoice::parties::participant_for;
use kernel::{AppError, AppResult};
use serde::Serialize;
use tokio::time::error::Elapsed;
use utoipa::ToSchema;

use crate::access_point::{AccessPoint, ApError, Reachability};
use crate::participant::ParticipantId;

pub const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PeppolReachability {
    Reachable,
    NotRegistered,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct PeppolLookup {
    pub participant: Option<String>,
    pub reachability: PeppolReachability,
    pub document_types: Vec<String>,
}

pub fn verdict(
    answer: Result<Result<Reachability, ApError>, Elapsed>,
) -> (PeppolReachability, Vec<String>) {
    match answer {
        Ok(Ok(Reachability::Reachable { document_types })) => {
            (PeppolReachability::Reachable, document_types)
        }
        Ok(Ok(Reachability::NotRegistered)) => (PeppolReachability::NotRegistered, Vec::new()),
        _ => (PeppolReachability::Unknown, Vec::new()),
    }
}

pub async fn lookup_client(
    coc: Option<&str>,
    vat: Option<&str>,
    access_point: &dyn AccessPoint,
) -> AppResult<PeppolLookup> {
    let Some((scheme, value)) = participant_for(coc, vat) else {
        return Ok(PeppolLookup {
            participant: None,
            reachability: PeppolReachability::Unknown,
            document_types: Vec::new(),
        });
    };
    let participant = ParticipantId::new(scheme, value).map_err(AppError::from)?;
    let answer = tokio::time::timeout(LOOKUP_TIMEOUT, access_point.lookup(&participant)).await;
    let (reachability, document_types) = verdict(answer);
    Ok(PeppolLookup {
        participant: Some(participant.to_string()),
        reachability,
        document_types,
    })
}
