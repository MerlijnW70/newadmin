use std::collections::HashMap;

use db::DbError;
use kernel::money::{
    Currency, Discount, DocumentInput, LineAmount, Money, MoneyError, Quantity, Totals, UnitPrice,
    VatRate, compute_totals, within_limit,
};
use kernel::{AppError, AppResult};
use rust_decimal::Decimal;
use serde::de::DeserializeOwned;
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::frozen::{FrozenTotals, stored};
use crate::kind::DocumentStatus;
use crate::model::{
    Document, DocumentLine, DocumentRow, DocumentTotals, LINE_COLUMNS, LinePeriod, LineRow,
    LineVat, TierRow, VatBreakdown,
};
use crate::source::source_totals;
use crate::tiers::{Tier, next_tier, pricing};
use crate::validate::vat_category;

pub fn plain(value: Decimal) -> String {
    value.normalize().to_string()
}

fn vat_rate(category: &str, basis_points: i32) -> Result<VatRate, MoneyError> {
    let category = vat_category(category).ok_or(MoneyError::InvalidRate)?;
    let basis_points = u32::try_from(basis_points).map_err(|_| MoneyError::InvalidRate)?;
    VatRate::new(category, basis_points)
}

fn discount(basis_points: Option<i32>) -> Result<Option<Discount>, MoneyError> {
    basis_points
        .map(|value| {
            u32::try_from(value)
                .map(|basis_points| Discount::Percent { basis_points })
                .map_err(|_| MoneyError::InvalidDiscount)
        })
        .transpose()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Priced {
    amount: LineAmount,
    optional: bool,
    tiers: Vec<Tier>,
    effective: UnitPrice,
    next: Option<Tier>,
}

fn tier(row: &TierRow) -> Result<Tier, MoneyError> {
    Ok(Tier {
        from_quantity: Quantity::from_decimal(row.from_quantity)?,
        unit_price: UnitPrice::from_decimal(row.unit_price, Currency::Eur)?,
    })
}

fn priced(row: &LineRow) -> Result<Priced, MoneyError> {
    let quantity = Quantity::from_decimal(row.quantity)?;
    let price = UnitPrice::from_decimal(row.unit_price, Currency::Eur)?;
    let tiers = row.tiers.iter().map(tier).collect::<Result<Vec<_>, _>>()?;
    let priced = pricing(row.tier_mode, quantity, price, &tiers)?;
    let effective = priced.effective;
    Ok(Priced {
        amount: LineAmount {
            net: priced.net,
            vat: vat_rate(&row.vat_category, row.vat_basis_points)?,
        },
        optional: row.optional,
        next: next_tier(quantity, &tiers),
        tiers,
        effective,
    })
}

fn amounts(lines: &[Priced], optional: bool) -> Vec<LineAmount> {
    let chosen = lines.iter().filter(|line| line.optional == optional);
    chosen.map(|line| line.amount).collect()
}

fn totals(discount_basis_points: Option<i32>, lines: &[Priced]) -> Result<Totals, MoneyError> {
    let input = DocumentInput {
        currency: Currency::Eur,
        lines: amounts(lines, false),
        discount: discount(discount_basis_points)?,
    };
    compute_totals(&input)
}

fn optional_net(lines: &[Priced]) -> AppResult<String> {
    let nets = amounts(lines, true).into_iter().map(|amount| amount.net);
    Ok(Money::sum(nets, Currency::Eur)?.to_plain_string())
}

fn price_all(lines: &[LineRow]) -> Result<Vec<Priced>, MoneyError> {
    lines.iter().map(priced).collect()
}

fn fresh(discount_basis_points: Option<i32>, lines: &[Priced]) -> AppResult<FrozenTotals> {
    Ok(FrozenTotals {
        totals: totals_view(&totals(discount_basis_points, lines)?),
        optional_net: optional_net(lines)?,
    })
}

pub(crate) fn computed(
    discount_basis_points: Option<i32>,
    lines: &[LineRow],
) -> AppResult<FrozenTotals> {
    fresh(discount_basis_points, &price_all(lines)?)
}

pub(crate) fn within_limits(
    discount_basis_points: Option<i32>,
    lines: &[LineRow],
) -> Result<bool, MoneyError> {
    let priced = price_all(lines)?;
    let totals = totals(discount_basis_points, &priced)?;
    let nets = priced.iter().map(|line| line.amount.net);
    let sums = [totals.tax_exclusive, totals.vat_total, totals.payable];
    Ok(nets.chain(sums).all(within_limit))
}

pub(crate) fn payable_amount(discount: Option<i32>, lines: &[LineRow]) -> AppResult<Money> {
    Ok(totals(discount, &price_all(lines)?)?.payable)
}

pub(crate) fn payable(discount_basis_points: Option<i32>, lines: &[LineRow]) -> AppResult<String> {
    Ok(payable_amount(discount_basis_points, lines)?.to_plain_string())
}

fn totals_view(totals: &Totals) -> DocumentTotals {
    DocumentTotals {
        lines_net: totals.lines_net.to_plain_string(),
        allowance_total: totals.allowance_total.to_plain_string(),
        tax_exclusive: totals.tax_exclusive.to_plain_string(),
        vat_total: totals.vat_total.to_plain_string(),
        payable: totals.payable.to_plain_string(),
        breakdown: totals
            .breakdown
            .iter()
            .map(|group| VatBreakdown {
                category: group.rate.category().code().into(),
                basis_points: group.rate.basis_points(),
                lines_net: group.lines_net.to_plain_string(),
                allowance: group.allowance.to_plain_string(),
                taxable: group.taxable.to_plain_string(),
                tax: group.tax.to_plain_string(),
            })
            .collect(),
    }
}

fn period_view(row: &LineRow) -> Option<LinePeriod> {
    row.period_start.as_ref().map(|start| LinePeriod {
        start: start.clone(),
        end: row.period_end.clone(),
        label: row.period_label.clone(),
    })
}

fn line_view(row: LineRow, priced: &Priced) -> DocumentLine {
    let amount = priced.amount;
    DocumentLine {
        period: period_view(&row),
        tier_mode: row.tier_mode,
        id: row.id,
        position: row.position,
        quantity: plain(row.quantity),
        unit: row.unit,
        unit_price: plain(row.unit_price),
        vat: LineVat {
            category: amount.vat.category().code().into(),
            basis_points: amount.vat.basis_points(),
        },
        net: amount.net.to_plain_string(),
        description: row.description,
        details: row.details,
        kind: row.kind,
        optional: row.optional,
        tiers: priced.tiers.iter().map(Tier::view).collect(),
        effective_unit_price: plain(priced.effective.amount()),
        next_tier: priced.next.as_ref().map(Tier::view),
    }
}

fn snapshot<T: DeserializeOwned>(text: Option<String>) -> AppResult<Option<T>> {
    text.map(|text| serde_json::from_str(&text))
        .transpose()
        .map_err(|error| AppError::Internal(format!("stored snapshot is invalid: {error}")))
}

pub(crate) fn build(
    row: DocumentRow,
    frozen: Option<String>,
    lines: Vec<LineRow>,
) -> AppResult<Document> {
    let priced = price_all(&lines)?;
    let fixed = if row.status == DocumentStatus::Draft {
        fresh(row.discount_basis_points, &priced)?
    } else {
        stored(frozen)?
    };
    let discount_basis_points =
        discount(row.discount_basis_points)?.map(|Discount::Percent { basis_points }| basis_points);
    let source_totals = source_totals(&row);
    Ok(Document {
        id: row.id,
        kind: row.kind,
        status: row.status,
        client_id: row.client_id,
        locale: row.locale,
        currency: row.currency,
        discount_basis_points,
        notes: row.notes,
        buyer_reference: row.buyer_reference,
        subject: row.subject,
        intro: row.intro,
        lines: lines
            .into_iter()
            .zip(&priced)
            .map(|(line, priced)| line_view(line, priced))
            .collect(),
        totals: fixed.totals,
        source_totals,
        optional_lines_net: fixed.optional_net,
        number: row.number,
        issue_date: row.issue_date,
        due_date: row.due_date,
        valid_until: row.valid_until,
        issued_at: row.issued_at,
        seller: snapshot(row.seller)?,
        buyer: snapshot(row.buyer)?,
        related: None,
        credit_notes: Vec::new(),
        credited_total: None,
        open_total: None,
        converted_to: None,
        acceptance: None,
        created_at: row.created_at,
        updated_at: row.updated_at,
        version: row.version,
    })
}

pub(crate) fn attach_tiers(lines: &mut [LineRow], tiers: Vec<TierRow>) {
    let mut grouped: HashMap<Uuid, Vec<TierRow>> = HashMap::new();
    for tier in tiers {
        grouped.entry(tier.line_id).or_default().push(tier);
    }
    for line in lines {
        line.tiers = grouped.remove(&line.id).unwrap_or_default();
    }
}

pub(crate) async fn load_lines(conn: &mut PgConnection, ids: &[Uuid]) -> AppResult<Vec<LineRow>> {
    let sql = format!(
        "SELECT {LINE_COLUMNS} FROM document_lines WHERE document_id = ANY($1) \
         ORDER BY document_id, position"
    );
    let mut rows: Vec<LineRow> = sqlx::query_as(&sql)
        .bind(ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(DbError::from)?;
    let line_ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let tiers = sqlx::query_as(
        "SELECT line_id, from_quantity, unit_price FROM document_line_tiers \
         WHERE line_id = ANY($1) ORDER BY line_id, from_quantity",
    )
    .bind(line_ids)
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    attach_tiers(&mut rows, tiers);
    Ok(rows)
}

pub use crate::relation::load_document;

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
