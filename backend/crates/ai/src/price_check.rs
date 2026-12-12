use db::Db;
use documents::{LineKind, PriceEntry, Unit, latest_at_price};
use kernel::money::{Currency, UnitPrice};
use kernel::{AppResult, TenantId};
use proposals::get_proposal;
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

pub const CHECKED_TOOLS: [&str; 2] = ["documents.add_line", "documents.update_line"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum PriceStatus {
    Sourced,
    Missing,
    Unsourced,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct LineCheck {
    pub step: i32,
    pub description: String,
    pub unit: String,
    pub unit_price: String,
    pub status: PriceStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<PriceEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tiers_checked: Option<bool>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, ToSchema)]
pub struct PriceTotals {
    pub lines: usize,
    pub sourced: usize,
    pub missing: usize,
    pub unsourced: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct PriceCheck {
    pub proposal_id: Uuid,
    pub lines: Vec<LineCheck>,
    pub totals: PriceTotals,
}

fn text(line: &Value, field: &str) -> String {
    line[field].as_str().unwrap_or_default().to_string()
}

fn has_tiers(line: &Value) -> bool {
    line["tiers"]
        .as_array()
        .is_some_and(|tiers| !tiers.is_empty())
}

fn is_discount(line: &Value) -> bool {
    line["kind"].as_str() == Some(LineKind::Discount.as_str())
}

async fn status_of(
    db: &Db,
    tenant: TenantId,
    line: &Value,
) -> AppResult<(PriceStatus, Option<PriceEntry>)> {
    if is_discount(line) {
        return Ok((PriceStatus::Skipped, None));
    }
    let Ok(price) = UnitPrice::parse(&text(line, "unit_price"), Currency::Eur) else {
        return Ok((PriceStatus::Unsourced, None));
    };
    if price.amount().is_zero() {
        return Ok((PriceStatus::Missing, None));
    }
    let Some(unit) = Unit::parse(&text(line, "unit")) else {
        return Ok((PriceStatus::Unsourced, None));
    };
    let description = text(line, "description");
    match latest_at_price(db, tenant, &description, unit, price).await? {
        Some(entry) => Ok((PriceStatus::Sourced, Some(entry))),
        None => Ok((PriceStatus::Unsourced, None)),
    }
}

fn count(totals: &mut PriceTotals, status: PriceStatus) {
    totals.lines += 1;
    match status {
        PriceStatus::Sourced => totals.sourced += 1,
        PriceStatus::Missing => totals.missing += 1,
        PriceStatus::Unsourced => totals.unsourced += 1,
        PriceStatus::Skipped => {}
    }
}

pub async fn price_check(db: &Db, tenant: TenantId, proposal_id: Uuid) -> AppResult<PriceCheck> {
    let proposal = get_proposal(db, tenant, proposal_id).await?;
    let mut lines = Vec::new();
    let mut totals = PriceTotals::default();
    for step in &proposal.steps {
        if !CHECKED_TOOLS.contains(&step.tool.as_str()) {
            continue;
        }
        let Some(line) = step.input.get("line").filter(|line| line.is_object()) else {
            continue;
        };
        let (status, source) = status_of(db, tenant, line).await?;
        count(&mut totals, status);
        lines.push(LineCheck {
            step: step.position,
            description: text(line, "description"),
            unit: text(line, "unit"),
            unit_price: text(line, "unit_price"),
            status,
            source,
            tiers_checked: has_tiers(line).then_some(false),
        });
    }
    Ok(PriceCheck {
        proposal_id,
        lines,
        totals,
    })
}
