use std::collections::{HashMap, HashSet};

use db::{Db, DbError};
use kernel::{AppResult, TenantId};
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::batch::{ImportBatch, ImportSource, check_size};
use crate::clients::plan_clients;
use crate::counters::raises;
use crate::documents::{ValidDocument, plan_documents};
use crate::report::{ActionCounts, ImportCounts, ImportReport, RecordKind};

pub(crate) struct Prepared {
    pub(crate) report: ImportReport,
    pub(crate) valid: Vec<Option<ValidDocument>>,
    pub(crate) client_refs: HashMap<String, Uuid>,
}

pub(crate) async fn load_refs(
    conn: &mut PgConnection,
    source: ImportSource,
    kind: RecordKind,
    ids: Vec<&str>,
) -> AppResult<HashMap<String, Uuid>> {
    let rows: Vec<(String, Uuid)> = sqlx::query_as(
        "SELECT external_id, target_id FROM import_refs \
         WHERE source = $1 AND record_kind = $2 AND external_id = ANY($3)",
    )
    .bind(source.as_str())
    .bind(kind.as_str())
    .bind(ids)
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    Ok(rows.into_iter().collect())
}

pub(crate) async fn prepare(
    conn: &mut PgConnection,
    tenant: TenantId,
    source: ImportSource,
    batch: &ImportBatch,
) -> AppResult<Prepared> {
    check_size(batch)?;
    let client_ids = batch
        .clients
        .iter()
        .map(|c| c.external_id.as_str())
        .chain(
            batch
                .documents
                .iter()
                .map(|d| d.client_external_id.as_str()),
        )
        .collect();
    let client_refs = load_refs(&mut *conn, source, RecordKind::Client, client_ids).await?;
    let (clients, mut errors, mut warnings) = plan_clients(&mut *conn, batch, &client_refs).await?;
    let known: HashSet<&str> = batch
        .clients
        .iter()
        .map(|c| c.external_id.as_str())
        .chain(client_refs.keys().map(String::as_str))
        .collect();
    let document_ids = batch.documents.iter().map(|d| d.external_id.as_str());
    let refs = load_refs(
        &mut *conn,
        source,
        RecordKind::Document,
        document_ids.collect(),
    )
    .await?;
    let documents = plan_documents(&mut *conn, batch, &refs, &known).await?;
    let counters = raises(&mut *conn, tenant, batch, &documents.plans).await?;
    errors.extend(documents.errors);
    warnings.extend(documents.warnings);
    let counts = ImportCounts {
        clients: ActionCounts::of(clients.iter().map(|plan| plan.action)),
        documents: ActionCounts::of(documents.plans.iter().map(|plan| plan.action)),
        opening_balances: documents.opening_balances,
    };
    let report = ImportReport {
        source,
        clients,
        documents: documents.plans,
        errors,
        warnings,
        counters,
        counts,
    };
    Ok(Prepared {
        report,
        valid: documents.valid,
        client_refs,
    })
}

pub async fn plan(
    conn: &mut PgConnection,
    tenant: TenantId,
    source: ImportSource,
    batch: &ImportBatch,
) -> AppResult<ImportReport> {
    Ok(prepare(conn, tenant, source, batch).await?.report)
}

pub async fn dry_run(
    db: &Db,
    tenant: TenantId,
    source: ImportSource,
    batch: &ImportBatch,
) -> AppResult<ImportReport> {
    let mut tx = db.tenant_tx(tenant).await?;
    let report = plan(tx.conn(), tenant, source, batch).await;
    tx.rollback().await?;
    report
}
