use documents::{Document, DocumentLine, LinePeriod, TierMode};
use kernel::format::{date, money};
use kernel::{AppResult, Locale};

use crate::build::{filled, vat_label};
use crate::format::{price, quantity};
use crate::labels::unit_label;
use crate::model::LineRow;

pub fn period_text(period: &LinePeriod, locale: Locale) -> AppResult<String> {
    let start = date(&period.start, locale)?;
    let dates = match &period.end {
        Some(end) => format!("{start} – {}", date(end, locale)?),
        None => start,
    };
    Ok(match &period.label {
        Some(label) => format!("{label} {dates}"),
        None => dates,
    })
}

pub fn details(line: &DocumentLine, locale: Locale) -> AppResult<(String, Vec<String>)> {
    let mut description = line.description.lines().map(str::to_string);
    let title = description.next().unwrap_or_default();
    let mut details: Vec<String> = description.collect();
    details.extend(filled(line.details.as_deref()));
    if let Some(period) = &line.period {
        details.push(period_text(period, locale)?);
    }
    Ok((title, details))
}

fn row(line: &DocumentLine, position: Option<String>, locale: Locale) -> AppResult<LineRow> {
    let unit_price = match line.tier_mode {
        TierMode::Package => &line.unit_price,
        TierMode::Unit => &line.effective_unit_price,
    };
    let (title, details) = details(line, locale)?;
    let shown = quantity(&line.quantity, locale)?;
    Ok(LineRow {
        position,
        title,
        details,
        quantity: format!("{shown} {}", unit_label(line.unit, locale)),
        unit_price: price(unit_price, locale)?,
        vat: vat_label(&line.vat.category, line.vat.basis_points, locale),
        amount: money(&line.net, locale)?,
    })
}

pub fn rows(document: &Document, locale: Locale) -> AppResult<(Vec<LineRow>, Vec<LineRow>)> {
    let mut lines = Vec::new();
    let mut optional = Vec::new();
    for line in &document.lines {
        if line.optional {
            optional.push(row(line, None, locale)?);
        } else {
            let position = (lines.len() + 1).to_string();
            lines.push(row(line, Some(position), locale)?);
        }
    }
    Ok((lines, optional))
}
