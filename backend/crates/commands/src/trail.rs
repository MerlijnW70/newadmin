use db::{Db, DbError};
use kernel::{AppError, AppResult, TenantId};
use serde::Serialize;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::audit::{AuditEntry, SubjectType, entry};

pub const DEFAULT_EXPORT_LIMIT: i64 = 1000;
pub const MAX_EXPORT_LIMIT: i64 = 5000;

const TRAIL_COLUMNS: &str = "id, actor_user_id, actor_kind, command, outcome, error_code, \
     input::text, to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), \
     subject_type, subject_id, proposal_id, ai_model";

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct TrailEntry {
    #[serde(flatten)]
    pub entry: AuditEntry,
    pub subject_type: Option<SubjectType>,
    pub subject_id: Option<Uuid>,
    pub proposal_id: Option<Uuid>,
    pub ai_model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct TrailPage {
    pub entries: Vec<TrailEntry>,
    pub next_after_id: Option<i64>,
}

type TrailRow = (
    i64,
    Option<Uuid>,
    String,
    String,
    String,
    Option<String>,
    String,
    String,
    Option<String>,
    Option<Uuid>,
    Option<Uuid>,
    Option<String>,
);

pub fn clamp_export_limit(limit: Option<i64>) -> i64 {
    limit
        .unwrap_or(DEFAULT_EXPORT_LIMIT)
        .clamp(1, MAX_EXPORT_LIMIT)
}

fn subject_of(text: Option<String>) -> AppResult<Option<SubjectType>> {
    text.map(|text| {
        SubjectType::parse(&text)
            .ok_or_else(|| AppError::Internal(format!("unknown subject type: {text}")))
    })
    .transpose()
}

fn trail_entry(row: TrailRow) -> AppResult<TrailEntry> {
    let (
        id,
        actor,
        kind,
        command,
        outcome,
        error_code,
        input,
        created_at,
        subject,
        subject_id,
        proposal_id,
        ai_model,
    ) = row;
    let audit = (
        id, actor, kind, command, outcome, error_code, input, created_at,
    );
    Ok(TrailEntry {
        entry: entry(audit)?,
        subject_type: subject_of(subject)?,
        subject_id,
        proposal_id,
        ai_model,
    })
}

pub fn next_after(entries: &[TrailEntry], limit: i64) -> Option<i64> {
    let full = i64::try_from(entries.len()).is_ok_and(|count| count == limit);
    entries.last().filter(|_| full).map(|last| last.entry.id)
}

pub async fn subject_trail(
    db: &Db,
    tenant: TenantId,
    subject: SubjectType,
    id: Uuid,
) -> AppResult<Vec<TrailEntry>> {
    let mut tx = db.tenant_tx(tenant).await?;
    let sql = format!(
        "SELECT {TRAIL_COLUMNS} FROM audit_log \
         WHERE organization_id = $1 AND subject_type = $2 AND subject_id = $3 ORDER BY id"
    );
    let rows: Vec<TrailRow> = sqlx::query_as(&sql)
        .bind(tenant.as_uuid())
        .bind(subject.as_str())
        .bind(id)
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    rows.into_iter().map(trail_entry).collect()
}

pub async fn export_trail(
    db: &Db,
    tenant: TenantId,
    after_id: Option<i64>,
    limit: Option<i64>,
) -> AppResult<TrailPage> {
    let limit = clamp_export_limit(limit);
    let mut tx = db.tenant_tx(tenant).await?;
    let sql = format!(
        "SELECT {TRAIL_COLUMNS} FROM audit_log \
         WHERE organization_id = $1 AND id > COALESCE($2, 0) ORDER BY id LIMIT $3"
    );
    let rows: Vec<TrailRow> = sqlx::query_as(&sql)
        .bind(tenant.as_uuid())
        .bind(after_id)
        .bind(limit)
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    let entries = rows
        .into_iter()
        .map(trail_entry)
        .collect::<AppResult<Vec<_>>>()?;
    let next_after_id = next_after(&entries, limit);
    Ok(TrailPage {
        entries,
        next_after_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: i64, subject: Option<&str>) -> TrailRow {
        (
            id,
            None,
            "ai".into(),
            "clients.create".into(),
            "ok".into(),
            None,
            "{}".into(),
            "2026-01-02T03:04:05.000006Z".into(),
            subject.map(String::from),
            Some(Uuid::from_u128(5)),
            Some(Uuid::from_u128(6)),
            Some("fictional-model".into()),
        )
    }

    #[test]
    fn export_limits_default_to_a_thousand_and_clamp_to_five_thousand() {
        let cases = [
            (None, 1000),
            (Some(i64::MIN), 1),
            (Some(0), 1),
            (Some(1), 1),
            (Some(2), 2),
            (Some(4999), 4999),
            (Some(5000), 5000),
            (Some(5001), 5000),
            (Some(i64::MAX), 5000),
        ];
        for (limit, clamped) in cases {
            assert_eq!(clamp_export_limit(limit), clamped, "{limit:?}");
        }
    }

    #[test]
    fn rows_become_trail_entries() {
        let found = trail_entry(row(9, Some("client"))).unwrap();
        assert_eq!(found.entry.id, 9);
        assert_eq!(found.entry.command, "clients.create");
        assert_eq!(found.entry.actor_kind, "ai");
        assert_eq!(found.entry.input, serde_json::json!({}));
        assert_eq!(found.subject_type, Some(SubjectType::Client));
        assert_eq!(found.subject_id, Some(Uuid::from_u128(5)));
        assert_eq!(found.proposal_id, Some(Uuid::from_u128(6)));
        assert_eq!(found.ai_model.as_deref(), Some("fictional-model"));
        assert_eq!(trail_entry(row(1, None)).unwrap().subject_type, None);
        let unknown = trail_entry(row(1, Some("invoice")));
        assert_eq!(
            unknown,
            Err(AppError::Internal("unknown subject type: invoice".into()))
        );
        assert!(matches!(
            trail_entry((
                row(1, None).0,
                None,
                String::new(),
                String::new(),
                String::new(),
                None,
                "x".into(),
                String::new(),
                None,
                None,
                None,
                None
            )),
            Err(AppError::Internal(_))
        ));
    }

    #[test]
    fn the_next_cursor_is_the_last_id_of_a_full_page() {
        let entries: Vec<TrailEntry> = [3, 7]
            .into_iter()
            .map(|id| trail_entry(row(id, None)).unwrap())
            .collect();
        assert_eq!(next_after(&entries, 2), Some(7));
        assert_eq!(next_after(&entries, 3), None);
        assert_eq!(next_after(&entries, 1), None);
        assert_eq!(next_after(&[], 1), None);
    }

    #[test]
    fn trail_entries_serialize_flat() {
        let json = serde_json::to_value(trail_entry(row(4, Some("payment"))).unwrap()).unwrap();
        assert_eq!(json["id"], 4);
        assert_eq!(json["subject_type"], "payment");
        assert_eq!(json["ai_model"], "fictional-model");
        assert_eq!(json["proposal_id"], Uuid::from_u128(6).to_string());
    }
}
