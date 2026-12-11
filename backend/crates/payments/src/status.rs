use kernel::AppError;
use kernel::money::{Currency, Money};
use numbering::Date;

use crate::model::PaymentSummary;

pub const OPEN: &str = "open";
pub const PARTIAL: &str = "partial";
pub const SETTLED: &str = "settled";
pub const OVERPAID: &str = "overpaid";
pub const UNSETTLED: &str = "unsettled";
pub const OVERDUE: &str = "overdue";
pub const ALL: &str = "all";
pub const FILTERS: [&str; 7] = [UNSETTLED, OPEN, PARTIAL, OVERDUE, OVERPAID, SETTLED, ALL];
pub const INVALID_STATUS: &str = "invalid_status";

pub fn days_from_civil((year, month, day): Date) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month = i64::from(month);
    let shifted = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * shifted + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn status_of(outstanding: i64, paid: i64) -> &'static str {
    if outstanding == 0 {
        SETTLED
    } else if outstanding < 0 {
        OVERPAID
    } else if paid == 0 {
        OPEN
    } else {
        PARTIAL
    }
}

fn late_days(outstanding: i64, due_date: Option<Date>, today: Date) -> i64 {
    match due_date {
        Some(due_date) if outstanding > 0 && due_date < today => {
            days_from_civil(today) - days_from_civil(due_date)
        }
        _ => 0,
    }
}

pub fn summarize(due: Money, paid: Money, due_date: Option<Date>, today: Date) -> PaymentSummary {
    let outstanding = due.cents().saturating_sub(paid.cents());
    let days_overdue = late_days(outstanding, due_date, today);
    PaymentSummary {
        due: due.to_plain_string(),
        paid: paid.to_plain_string(),
        outstanding: Money::from_cents(outstanding, Currency::Eur).to_plain_string(),
        status: status_of(outstanding, paid.cents()).into(),
        overdue: days_overdue > 0,
        days_overdue,
    }
}

pub fn check_filter(status: Option<String>) -> Result<String, AppError> {
    let status = status.unwrap_or_else(|| UNSETTLED.into());
    if FILTERS.contains(&status.as_str()) {
        Ok(status)
    } else {
        Err(AppError::BadRequest {
            code: INVALID_STATUS,
            message: format!("Unknown receivables status: {status}"),
        })
    }
}

pub fn matches(filter: &str, status: &str, overdue: bool) -> bool {
    let unsettled = status == OPEN || status == PARTIAL;
    match filter {
        ALL => true,
        UNSETTLED => unsettled,
        OVERDUE => overdue,
        other => status == other,
    }
}
