use db::{Db, DbError};
use kernel::{AppError, AppResult, TenantId};
use serde_json::Value;
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::model::{
    PROPOSAL_COLUMNS, Proposal, ProposalRow, ProposalStep, STATUSES, STEP_COLUMNS, StepRow,
    effect_of,
};

pub const DEFAULT_LIMIT: i64 = 50;
pub const MAX_LIMIT: i64 = 100;
pub const INVALID_STATUS: &str = "invalid_status";
pub const ATTENTION: &str = "(status IN ('pending', 'failed') \
     OR (status = 'applied' AND approval = 'auto_approved' AND acknowledged_at IS NULL))";

pub fn clamp_limit(limit: Option<i64>) -> i64 {
    limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT)
}

pub fn check_status(status: Option<String>) -> AppResult<Option<String>> {
    match status {
        Some(status) if !STATUSES.contains(&status.as_str()) => Err(AppError::BadRequest {
            code: INVALID_STATUS,
            message: format!("Unknown proposal status: {status}"),
        }),
        status => Ok(status),
    }
}

fn json(text: &str) -> AppResult<Value> {
    serde_json::from_str(text).map_err(|error| AppError::Internal(error.to_string()))
}

fn step(row: &StepRow) -> AppResult<ProposalStep> {
    Ok(ProposalStep {
        position: row.position,
        tool: row.tool.clone(),
        effect: effect_of(&row.tool),
        input: json(&row.input)?,
        output: row.output.as_deref().map(json).transpose()?,
    })
}

async fn steps_of(conn: &mut PgConnection, ids: &[Uuid]) -> AppResult<Vec<StepRow>> {
    let sql = format!(
        "SELECT {STEP_COLUMNS} FROM ai_proposal_steps WHERE proposal_id = ANY($1) \
         ORDER BY proposal_id, position"
    );
    let rows = sqlx::query_as(&sql)
        .bind(ids)
        .fetch_all(conn)
        .await
        .map_err(DbError::from)?;
    Ok(rows)
}

async fn assemble(conn: &mut PgConnection, rows: Vec<ProposalRow>) -> AppResult<Vec<Proposal>> {
    let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let steps = steps_of(conn, &ids).await?;
    rows.into_iter()
        .map(|row| {
            let own = steps.iter().filter(|s| s.proposal_id == row.id);
            let own = own.map(step).collect::<AppResult<Vec<_>>>()?;
            Ok(row.with_steps(own))
        })
        .collect()
}

pub(crate) async fn load(conn: &mut PgConnection, id: Uuid) -> AppResult<Proposal> {
    let sql = format!("SELECT {PROPOSAL_COLUMNS} FROM ai_proposals WHERE id = $1");
    let row: Option<ProposalRow> = sqlx::query_as(&sql)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(DbError::from)?;
    let row = row.ok_or(AppError::NotFound)?;
    let mut found = assemble(conn, vec![row]).await?;
    found.pop().ok_or(AppError::NotFound)
}

pub async fn get_proposal(db: &Db, tenant: TenantId, id: Uuid) -> AppResult<Proposal> {
    let mut tx = db.tenant_tx(tenant).await?;
    let proposal = load(tx.conn(), id).await?;
    tx.commit().await?;
    Ok(proposal)
}

pub async fn list_proposals(
    db: &Db,
    tenant: TenantId,
    status: Option<String>,
    attention: Option<bool>,
    limit: Option<i64>,
) -> AppResult<Vec<Proposal>> {
    let status = check_status(status)?;
    let mut tx = db.tenant_tx(tenant).await?;
    let sql = format!(
        "SELECT {PROPOSAL_COLUMNS} FROM ai_proposals WHERE ($1::text IS NULL OR status = $1) \
         AND ($2::bool IS NOT TRUE OR {ATTENTION}) \
         ORDER BY ($2::bool IS TRUE AND status = 'pending' AND due_at < now()) DESC, \
         created_at DESC, id DESC LIMIT $3"
    );
    let rows = sqlx::query_as(&sql)
        .bind(status)
        .bind(attention)
        .bind(clamp_limit(limit))
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    let proposals = assemble(tx.conn(), rows).await?;
    tx.commit().await?;
    Ok(proposals)
}
