use db::clock::{business_date, business_start};
use db::{Db, DbError};
use kernel::Code;
use kernel::{AppError, AppResult, TenantId};
use serde::Serialize;
use sqlx::PgConnection;
use utoipa::ToSchema;

pub const RANGE_INVALID: Code = Code::new("ai_metrics_range_invalid");
pub const MAX_RANGE_DAYS: i32 = 366;
pub const DEFAULT_DAYS: i32 = 30;
pub const CORRECTION_DAYS: i32 = 30;
pub const NONE: &str = "none";
pub const RATE_SCALE: i64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReversalKey {
    Subject,
    InputId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CorrectionPair {
    pub applied: &'static str,
    pub reversal: Option<(&'static str, ReversalKey)>,
}

pub const CORRECTION_PAIRS: [CorrectionPair; 4] = [
    CorrectionPair {
        applied: "payments.record",
        reversal: Some(("payments.void", ReversalKey::Subject)),
    },
    CorrectionPair {
        applied: "bank.match_transaction",
        reversal: Some(("bank.reopen_transaction", ReversalKey::Subject)),
    },
    CorrectionPair {
        applied: "documents.issue",
        reversal: Some(("documents.credit_invoice", ReversalKey::InputId)),
    },
    CorrectionPair {
        applied: "inbox.record_fields",
        reversal: None,
    },
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ToSchema)]
pub struct MetricCounts {
    pub created: i64,
    pub pending: i64,
    pub rejected: i64,
    pub failed: i64,
    pub applied: i64,
    pub auto_applied: i64,
    pub approved_unedited: i64,
    pub approved_edited: i64,
    pub corrections: i64,
    pub unedited_rate: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct MetricGroup {
    pub origin: String,
    pub tool: String,
    pub model: String,
    pub counts: MetricCounts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct AiMetrics {
    #[schema(format = Date)]
    pub from: String,
    #[schema(format = Date)]
    pub to: String,
    #[schema(format = DateTime)]
    pub edits_counted_since: Option<String>,
    pub correction_days: i32,
    pub corrections_basis: String,
    pub groups: Vec<MetricGroup>,
    pub totals: MetricCounts,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
struct GroupRow {
    origin: String,
    tool: String,
    model: String,
    created: i64,
    pending: i64,
    rejected: i64,
    failed: i64,
    applied: i64,
    auto_applied: i64,
    approved_unedited: i64,
    approved_edited: i64,
    corrections: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
struct Window {
    from_date: String,
    to_date: String,
    days: i32,
}

pub fn range_invalid() -> AppError {
    AppError::BadRequest {
        code: RANGE_INVALID,
        message: format!(
            "The range must be valid YYYY-MM-DD dates, from not after to, \
             and at most {MAX_RANGE_DAYS} days"
        ),
    }
}

pub fn well_formed(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

pub fn check_days(days: i32) -> AppResult<()> {
    if (0..=MAX_RANGE_DAYS).contains(&days) {
        Ok(())
    } else {
        Err(range_invalid())
    }
}

pub fn unedited_rate(counts: &MetricCounts) -> Option<String> {
    let denominator = counts.applied + counts.rejected;
    if denominator == 0 {
        return None;
    }
    let numerator = counts.approved_unedited + counts.auto_applied;
    let scaled = (2 * numerator * RATE_SCALE + denominator) / (2 * denominator);
    Some(format!(
        "{}.{:04}",
        scaled / RATE_SCALE,
        scaled % RATE_SCALE
    ))
}

pub fn total(groups: &[MetricGroup]) -> MetricCounts {
    let mut sum = MetricCounts::default();
    for group in groups {
        let counts = &group.counts;
        sum.created += counts.created;
        sum.pending += counts.pending;
        sum.rejected += counts.rejected;
        sum.failed += counts.failed;
        sum.applied += counts.applied;
        sum.auto_applied += counts.auto_applied;
        sum.approved_unedited += counts.approved_unedited;
        sum.approved_edited += counts.approved_edited;
        sum.corrections += counts.corrections;
    }
    sum.unedited_rate = unedited_rate(&sum);
    sum
}

pub fn corrections_basis() -> String {
    let pairs: Vec<String> = CORRECTION_PAIRS
        .iter()
        .map(|pair| match pair.reversal {
            Some((reversal, _)) => format!("{} reversed by {reversal}", pair.applied),
            None => format!("{} has no reversal yet", pair.applied),
        })
        .collect();
    format!(
        "Follow-up reversals within {CORRECTION_DAYS} days of applying: {}",
        pairs.join("; ")
    )
}

impl GroupRow {
    fn group(self) -> MetricGroup {
        let mut counts = MetricCounts {
            created: self.created,
            pending: self.pending,
            rejected: self.rejected,
            failed: self.failed,
            applied: self.applied,
            auto_applied: self.auto_applied,
            approved_unedited: self.approved_unedited,
            approved_edited: self.approved_edited,
            corrections: self.corrections,
            unedited_rate: None,
        };
        counts.unedited_rate = unedited_rate(&counts);
        MetricGroup {
            origin: self.origin,
            tool: self.tool,
            model: self.model,
            counts,
        }
    }
}

fn checked(text: Option<&str>) -> AppResult<Option<&str>> {
    match text {
        Some(text) if !well_formed(text) => Err(range_invalid()),
        other => Ok(other),
    }
}

async fn window(
    conn: &mut PgConnection,
    from: Option<&str>,
    to: Option<&str>,
) -> AppResult<Window> {
    let valid: bool = sqlx::query_scalar(
        "SELECT COALESCE(pg_input_is_valid($1, 'date'), true) \
         AND COALESCE(pg_input_is_valid($2, 'date'), true)",
    )
    .bind(from)
    .bind(to)
    .fetch_one(&mut *conn)
    .await
    .map_err(DbError::from)?;
    if !valid {
        return Err(range_invalid());
    }
    let sql = format!(
        "SELECT to_char(f, 'YYYY-MM-DD') AS from_date, to_char(t, 'YYYY-MM-DD') AS to_date, \
         (t - f)::int AS days \
         FROM (SELECT COALESCE($2::date, {} + 1) AS t) \
         AS end_day, LATERAL (SELECT COALESCE($1::date, t - $3::int) AS f) AS start_day",
        business_date("now()"),
    );
    let found: Window = sqlx::query_as(&sql)
        .bind(from)
        .bind(to)
        .bind(DEFAULT_DAYS)
        .fetch_one(conn)
        .await
        .map_err(DbError::from)?;
    check_days(found.days)?;
    Ok(found)
}

fn groups_sql() -> String {
    format!(
        "{GROUPS} WHERE p.created_at >= {} AND p.created_at < {} GROUP BY 1, 2, 3 ORDER BY 1, 2, 3",
        business_start("$1::date"),
        business_start("$2::date"),
    )
}

const GROUPS: &str = "SELECT p.origin, COALESCE(s.tool, 'none') AS tool, \
     COALESCE(p.model, 'none') AS model, count(*) AS created, \
     count(*) FILTER (WHERE p.status = 'pending') AS pending, \
     count(*) FILTER (WHERE p.status = 'rejected') AS rejected, \
     count(*) FILTER (WHERE p.status = 'failed') AS failed, \
     count(*) FILTER (WHERE p.status = 'applied') AS applied, \
     count(*) FILTER (WHERE p.status = 'applied' AND p.approval = 'auto_approved') \
     AS auto_applied, \
     count(*) FILTER (WHERE p.status = 'applied' AND p.approval = 'human_approved' \
     AND p.human_edits = 0) AS approved_unedited, \
     count(*) FILTER (WHERE p.status = 'applied' AND p.approval = 'human_approved' \
     AND p.human_edits > 0) AS approved_edited, \
     COALESCE(sum(c.corrections), 0)::bigint AS corrections \
     FROM ai_proposals p \
     LEFT JOIN LATERAL (SELECT tool FROM ai_proposal_steps \
     WHERE proposal_id = p.id ORDER BY position LIMIT 1) s ON true \
     LEFT JOIN LATERAL (SELECT count(*) AS corrections FROM audit_log a \
     JOIN unnest($3::text[], $4::text[], $5::bool[]) AS pair(applied, reversal, by_input) \
     ON a.command = pair.applied \
     WHERE p.status = 'applied' AND a.proposal_id = p.id AND a.outcome = 'ok' \
     AND a.subject_id IS NOT NULL AND EXISTS (SELECT 1 FROM audit_log r \
     WHERE r.command = pair.reversal AND r.outcome = 'ok' \
     AND CASE WHEN pair.by_input THEN r.input -> 'input' ->> 'id' = a.subject_id::text \
     ELSE r.subject_id = a.subject_id END \
     AND r.created_at >= a.created_at \
     AND r.created_at <= a.created_at + make_interval(hours => 24 * $6))) c ON true";

const EDITS_SINCE: &str = "SELECT to_char(min(created_at) AT TIME ZONE 'UTC', \
     'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') FROM ai_proposals WHERE edits_tracked";

async fn groups(conn: &mut PgConnection, window: &Window) -> AppResult<Vec<MetricGroup>> {
    let reversible = CORRECTION_PAIRS
        .iter()
        .filter_map(|pair| pair.reversal.map(|reversal| (pair.applied, reversal)));
    let (applied, reversals): (Vec<&str>, Vec<(&str, ReversalKey)>) = reversible.unzip();
    let commands: Vec<&str> = reversals.iter().map(|(command, _)| *command).collect();
    let by_input: Vec<bool> = reversals
        .iter()
        .map(|(_, key)| *key == ReversalKey::InputId)
        .collect();
    let sql = groups_sql();
    let rows: Vec<GroupRow> = sqlx::query_as(&sql)
        .bind(&window.from_date)
        .bind(&window.to_date)
        .bind(applied)
        .bind(commands)
        .bind(by_input)
        .bind(CORRECTION_DAYS)
        .fetch_all(conn)
        .await
        .map_err(DbError::from)?;
    Ok(rows.into_iter().map(GroupRow::group).collect())
}

pub async fn ai_metrics(
    db: &Db,
    tenant: TenantId,
    from: Option<&str>,
    to: Option<&str>,
) -> AppResult<AiMetrics> {
    let (from, to) = (checked(from)?, checked(to)?);
    let mut tx = db.tenant_tx(tenant).await?;
    let window = window(tx.conn(), from, to).await?;
    let groups = groups(tx.conn(), &window).await?;
    let edits_counted_since: Option<String> = sqlx::query_scalar(EDITS_SINCE)
        .fetch_one(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(AiMetrics {
        from: window.from_date,
        to: window.to_date,
        edits_counted_since,
        correction_days: CORRECTION_DAYS,
        corrections_basis: corrections_basis(),
        totals: total(&groups),
        groups,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(values: [i64; 9], rate: Option<&str>) -> MetricCounts {
        MetricCounts {
            created: values[0],
            pending: values[1],
            rejected: values[2],
            failed: values[3],
            applied: values[4],
            auto_applied: values[5],
            approved_unedited: values[6],
            approved_edited: values[7],
            corrections: values[8],
            unedited_rate: rate.map(String::from),
        }
    }

    #[test]
    fn r3_the_rate_is_unedited_over_applied_and_rejected() {
        let rate = |values: [i64; 9]| unedited_rate(&counts(values, None));
        assert_eq!(rate([0; 9]), None);
        assert_eq!(rate([5, 3, 0, 2, 0, 0, 0, 0, 0]), None);
        assert_eq!(rate([2, 0, 2, 0, 0, 0, 0, 0, 0]).as_deref(), Some("0.0000"));
        assert_eq!(rate([1, 0, 0, 0, 1, 1, 0, 0, 0]).as_deref(), Some("1.0000"));
        assert_eq!(rate([1, 0, 0, 0, 1, 0, 1, 0, 0]).as_deref(), Some("1.0000"));
        assert_eq!(rate([3, 0, 1, 0, 2, 1, 1, 0, 0]).as_deref(), Some("0.6667"));
        assert_eq!(rate([3, 0, 0, 0, 3, 0, 1, 2, 0]).as_deref(), Some("0.3333"));
        assert_eq!(rate([8, 0, 7, 0, 1, 0, 1, 0, 0]).as_deref(), Some("0.1250"));
        assert_eq!(
            rate([32, 0, 31, 0, 1, 1, 0, 0, 0]).as_deref(),
            Some("0.0313")
        );
        assert_eq!(
            rate([64, 0, 63, 0, 1, 1, 0, 0, 0]).as_deref(),
            Some("0.0156")
        );
        assert_eq!(rate([6, 0, 1, 0, 5, 2, 3, 0, 0]).as_deref(), Some("0.8333"));
    }

    #[test]
    fn r3_totals_sum_every_count_and_recompute_the_rate() {
        let group = |values, rate: Option<&str>| MetricGroup {
            origin: "chat".into(),
            tool: "none".into(),
            model: "none".into(),
            counts: counts(values, rate),
        };
        let groups = [
            group([1, 2, 3, 4, 5, 6, 7, 8, 9], Some("9.9999")),
            group([10, 20, 30, 40, 50, 60, 70, 80, 90], None),
        ];
        let expected = counts([11, 22, 33, 44, 55, 66, 77, 88, 99], Some("1.6250"));
        assert_eq!(total(&groups), expected);
        assert_eq!(total(&[]), counts([0; 9], None));
    }

    #[test]
    fn r4_range_limits_and_date_shapes() {
        assert_eq!((DEFAULT_DAYS, MAX_RANGE_DAYS), (30, 366));
        assert_eq!(check_days(0), Ok(()));
        assert_eq!(check_days(366), Ok(()));
        assert!(check_days(367).is_err());
        assert!(check_days(-1).is_err());
        assert!(well_formed("2026-03-01"));
        for bad in [
            "2026-3-01",
            "2026/03/01",
            "20260301xx",
            "2026-03-011",
            "today",
            "2026-0a-01",
        ] {
            assert!(!well_formed(bad), "{bad}");
        }
    }

    #[test]
    fn r3_the_correction_pairs_are_fixed_and_named() {
        let pair = |applied, reversal| CorrectionPair { applied, reversal };
        let expected = [
            pair(
                "payments.record",
                Some(("payments.void", ReversalKey::Subject)),
            ),
            pair(
                "bank.match_transaction",
                Some(("bank.reopen_transaction", ReversalKey::Subject)),
            ),
            pair(
                "documents.issue",
                Some(("documents.credit_invoice", ReversalKey::InputId)),
            ),
            pair("inbox.record_fields", None),
        ];
        assert_eq!(CORRECTION_PAIRS, expected);
        assert_eq!(CORRECTION_DAYS, 30);
        let basis = "Follow-up reversals within 30 days of applying: payments.record reversed by \
                 payments.void; bank.match_transaction reversed by bank.reopen_transaction; \
                 documents.issue reversed by documents.credit_invoice; inbox.record_fields has \
                 no reversal yet";
        assert_eq!(corrections_basis(), basis);
    }
}
