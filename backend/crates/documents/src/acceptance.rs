use db::DbError;
use kernel::{AppError, AppResult};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::frozen::FrozenTotals;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AcceptanceChannel {
    Manual,
    Portal,
}

impl AcceptanceChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            AcceptanceChannel::Manual => "manual",
            AcceptanceChannel::Portal => "portal",
        }
    }

    pub fn parse(value: &str) -> Option<AcceptanceChannel> {
        [AcceptanceChannel::Manual, AcceptanceChannel::Portal]
            .into_iter()
            .find(|channel| channel.as_str() == value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct QuantityChoice {
    pub line_id: Uuid,
    pub quantity: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct QuoteAcceptance {
    pub signer_name: String,
    pub signer_email: Option<String>,
    pub channel: AcceptanceChannel,
    #[schema(format = DateTime)]
    pub accepted_at: String,
    pub recorded_by: Option<Uuid>,
    pub included_optional: Vec<Uuid>,
    pub quantities: Vec<QuantityChoice>,
    pub totals: FrozenTotals,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewAcceptance<'a> {
    pub document_id: Uuid,
    pub tenant_id: Uuid,
    pub signer_name: &'a str,
    pub signer_email: Option<&'a str>,
    pub channel: AcceptanceChannel,
    pub recorded_by: Option<Uuid>,
    pub included_optional: &'a [Uuid],
    pub quantities: &'a [QuantityChoice],
    pub totals: &'a FrozenTotals,
}

pub type AcceptanceRow = (
    String,
    Option<String>,
    String,
    String,
    Option<Uuid>,
    String,
    String,
    String,
);

fn invalid(what: &str) -> AppError {
    AppError::Internal(format!("stored acceptance {what} is invalid"))
}

fn parsed<T: DeserializeOwned>(text: &str, what: &str) -> AppResult<T> {
    serde_json::from_str(text).map_err(|_| invalid(what))
}

fn json<T: Serialize>(value: &T) -> AppResult<String> {
    serde_json::to_string(value).map_err(|error| AppError::Internal(error.to_string()))
}

pub fn acceptance_of(row: AcceptanceRow) -> AppResult<QuoteAcceptance> {
    let (
        signer_name,
        signer_email,
        channel,
        accepted_at,
        recorded_by,
        included,
        quantities,
        totals,
    ) = row;
    Ok(QuoteAcceptance {
        signer_name,
        signer_email,
        channel: AcceptanceChannel::parse(&channel).ok_or_else(|| invalid("channel"))?,
        accepted_at,
        recorded_by,
        included_optional: parsed(&included, "included_optional")?,
        quantities: parsed(&quantities, "quantities")?,
        totals: parsed(&totals, "totals")?,
    })
}

pub async fn load_acceptance(
    conn: &mut PgConnection,
    id: Uuid,
) -> AppResult<Option<QuoteAcceptance>> {
    let row: Option<AcceptanceRow> = sqlx::query_as(
        "SELECT signer_name, signer_email, channel, \
         to_char(accepted_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), \
         recorded_by, included_optional::text, quantities::text, totals::text \
         FROM quote_acceptances WHERE document_id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    row.map(acceptance_of).transpose()
}

pub async fn record_acceptance(
    conn: &mut PgConnection,
    acceptance: NewAcceptance<'_>,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO quote_acceptances (document_id, tenant_id, signer_name, signer_email, \
         channel, recorded_by, included_optional, quantities, totals) \
         VALUES ($1, $2, $3, $4, $5, $6, $7::jsonb, $8::jsonb, $9::jsonb)",
    )
    .bind(acceptance.document_id)
    .bind(acceptance.tenant_id)
    .bind(acceptance.signer_name)
    .bind(acceptance.signer_email)
    .bind(acceptance.channel.as_str())
    .bind(acceptance.recorded_by)
    .bind(json(&acceptance.included_optional)?)
    .bind(json(&acceptance.quantities)?)
    .bind(json(acceptance.totals)?)
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

#[cfg(test)]
#[path = "acceptance_tests.rs"]
mod tests;
