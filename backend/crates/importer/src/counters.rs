use std::collections::BTreeMap;

use db::DbError;
use documents::DocumentKind;
use kernel::date::Date;
use kernel::{AppResult, TenantId};
use numbering::template::parse;
use numbering::{Period, SERIES_KINDS, Series, load_series, lock_series, period_key};
use sqlx::PgConnection;

use crate::batch::ImportBatch;
use crate::report::{Action, CounterRaise, DocumentPlan};

pub(crate) fn period_date(period: Period, issued: Date) -> Option<Date> {
    let year = issued.year();
    let century = year - year % 100;
    let short = period.short_year.map(|short| century + short);
    Date::from_ymd(
        period.year.or(short).unwrap_or(year),
        period.month.unwrap_or(issued.month()),
        1,
    )
}

pub(crate) fn raise_for(series: &Series, number: &str, issued: Date) -> Option<(String, i32)> {
    let (period, seq) = parse(&series.template, number)?;
    let seq = i32::try_from(seq).ok()?;
    Some((period_key(series.reset, period_date(period, issued)?), seq))
}

async fn last_value(
    conn: &mut PgConnection,
    tenant: TenantId,
    kind: DocumentKind,
    period: &str,
) -> AppResult<i32> {
    let last: Option<i32> = sqlx::query_scalar(
        "SELECT last_value FROM number_counters \
         WHERE organization_id = $1 AND kind = $2 AND period = $3",
    )
    .bind(tenant.as_uuid())
    .bind(kind.as_str())
    .bind(period)
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    Ok(last.unwrap_or(0))
}

pub(crate) async fn raises(
    conn: &mut PgConnection,
    tenant: TenantId,
    batch: &ImportBatch,
    plans: &[DocumentPlan],
) -> AppResult<Vec<CounterRaise>> {
    let mut best: BTreeMap<(&'static str, String), (DocumentKind, i32)> = BTreeMap::new();
    for kind in SERIES_KINDS {
        let creates: Vec<_> = batch
            .documents
            .iter()
            .zip(plans)
            .filter(|(document, plan)| plan.action == Action::Create && document.kind == kind)
            .filter_map(|(document, _)| {
                Some((document.number.as_str(), Date::parse(&document.issue_date)?))
            })
            .collect();
        if creates.is_empty() {
            continue;
        }
        lock_series(&mut *conn, tenant, kind).await?;
        let series = load_series(&mut *conn, tenant, kind).await?;
        for (number, issued) in creates {
            if let Some((period, seq)) = raise_for(&series, number, issued) {
                let entry = best.entry((kind.as_str(), period)).or_insert((kind, seq));
                entry.1 = entry.1.max(seq);
            }
        }
    }
    let mut found = Vec::new();
    for ((_, period), (kind, seq)) in best {
        if seq > last_value(&mut *conn, tenant, kind, &period).await? {
            found.push(CounterRaise {
                kind,
                period,
                next: i64::from(seq) + 1,
            });
        }
    }
    Ok(found)
}

pub(crate) async fn apply(
    conn: &mut PgConnection,
    tenant: TenantId,
    raises: &[CounterRaise],
) -> AppResult<()> {
    for raise in raises {
        sqlx::query(
            "INSERT INTO number_counters (organization_id, kind, period, last_value) \
             VALUES ($1, $2, $3, $4::int) \
             ON CONFLICT (organization_id, kind, period) \
             DO UPDATE SET last_value = GREATEST(number_counters.last_value, EXCLUDED.last_value)",
        )
        .bind(tenant.as_uuid())
        .bind(raise.kind.as_str())
        .bind(&raise.period)
        .bind(raise.next - 1)
        .execute(&mut *conn)
        .await
        .map_err(DbError::from)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periods_come_from_the_number_and_fall_back_to_the_issue_date() {
        let period = |year, short_year, month| Period {
            year,
            short_year,
            month,
        };
        let day = |year, month, day| Date::from_ymd(year, month, day);
        let issued = day(2026, 5, 17).unwrap();
        assert_eq!(
            period_date(period(Some(2025), None, Some(2)), issued),
            day(2025, 2, 1)
        );
        assert_eq!(
            period_date(period(None, Some(24), None), issued),
            day(2024, 5, 1)
        );
        assert_eq!(
            period_date(period(None, Some(3), None), day(2199, 1, 9).unwrap()),
            day(2103, 1, 1)
        );
        assert_eq!(
            period_date(period(Some(2025), Some(99), None), issued),
            day(2025, 5, 1)
        );
        assert_eq!(period_date(Period::default(), issued), day(2026, 5, 1));
        assert_eq!(period_date(period(None, None, Some(13)), issued), None);
    }

    #[test]
    fn only_numbers_the_counter_can_hold_raise_it() {
        let template = numbering::Template::parse("F-{YYYY}-{SEQ:4}").unwrap();
        let series = Series {
            template,
            text: String::new(),
            reset: numbering::Reset::Yearly,
            version: 0,
        };
        let issued = Date::from_ymd(2026, 1, 1).unwrap();
        let raise = raise_for(&series, "F-2025-2147483647", issued);
        assert_eq!(raise, Some(("2025".into(), i32::MAX)));
        assert_eq!(raise_for(&series, "F-2025-2147483648", issued), None);
        assert_eq!(raise_for(&series, "2025-118", issued), None);
    }
}
