use std::collections::HashMap;
use std::collections::hash_map::Entry;

use clients::CreateClient;
use commands::{Command, CommandCtx};
use db::DbError;
use db::clock::today;
use documents::model::ValidLine;
use documents::{DocumentStatus, freeze};
use invoicing::snapshot::{buyer, load_client, seller};
use kernel::date::Date;
use kernel::{AppError, AppResult, Permission, TenantId, UserId};
use org::load_profile;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::batch::{ImportBatch, ImportDocument, ImportSource, client_input};
use crate::clients::lenient;
use crate::codes::IMPORT_HAS_ERRORS;
use crate::counters::apply;
use crate::documents::{ValidDocument, opening_balance};
use crate::plan::prepare;
use crate::report::{Action, ImportResult, RecordKind};

pub const OPENING_BALANCE: &str = "opening_balance";
pub const OPENING_BALANCE_NOTE: &str = "Opening balance from import";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CommitImport {
    pub source: ImportSource,
    pub batch: ImportBatch,
}

pub fn import_has_errors() -> AppError {
    AppError::Conflict {
        code: IMPORT_HAS_ERRORS,
        message: "The import has errors; nothing was written".into(),
    }
}

fn unplanned() -> AppError {
    AppError::Internal("import plan without a client".into())
}

fn to_json<T: Serialize>(value: &T) -> AppResult<String> {
    serde_json::to_string(value).map_err(|error| AppError::Internal(error.to_string()))
}

struct Ref<'a> {
    source: ImportSource,
    kind: RecordKind,
    external_id: &'a str,
    target_id: Uuid,
}

async fn record_ref(conn: &mut PgConnection, tenant: TenantId, entry: Ref<'_>) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO import_refs (organization_id, source, record_kind, external_id, target_id) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(tenant.as_uuid())
    .bind(entry.source.as_str())
    .bind(entry.kind.as_str())
    .bind(entry.external_id)
    .bind(entry.target_id)
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

async fn insert_lines(
    conn: &mut PgConnection,
    tenant: TenantId,
    id: Uuid,
    lines: &[ValidLine],
) -> AppResult<()> {
    let positions: Vec<i32> = (1..).take(lines.len()).collect();
    sqlx::query(
        "INSERT INTO document_lines (organization_id, document_id, position, description, \
         quantity, unit, unit_price, vat_category, vat_basis_points, kind, optional) \
         SELECT $1, $2, line.position, line.description, line.quantity, line.unit, \
         line.unit_price, line.vat_category, line.vat_basis_points, line.kind, line.optional \
         FROM UNNEST($3::int[], $4::text[], $5::numeric[], $6::text[], $7::numeric[], \
         $8::text[], $9::bigint[], $10::text[], $11::bool[]) AS line(position, description, \
         quantity, unit, unit_price, vat_category, vat_basis_points, kind, optional)",
    )
    .bind(tenant.as_uuid())
    .bind(id)
    .bind(positions)
    .bind(
        lines
            .iter()
            .map(|l| l.description.clone())
            .collect::<Vec<_>>(),
    )
    .bind(lines.iter().map(|l| l.quantity.value()).collect::<Vec<_>>())
    .bind(lines.iter().map(|l| l.unit.as_str()).collect::<Vec<_>>())
    .bind(
        lines
            .iter()
            .map(|l| l.unit_price.amount())
            .collect::<Vec<_>>(),
    )
    .bind(
        lines
            .iter()
            .map(|l| l.vat.category().code())
            .collect::<Vec<_>>(),
    )
    .bind(
        lines
            .iter()
            .map(|l| i64::from(l.vat.basis_points()))
            .collect::<Vec<_>>(),
    )
    .bind(lines.iter().map(|l| l.kind.as_str()).collect::<Vec<_>>())
    .bind(lines.iter().map(|l| l.optional).collect::<Vec<_>>())
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

struct Parties<'a> {
    client_id: Uuid,
    seller: &'a str,
    buyer: &'a str,
}

async fn insert_document(
    conn: &mut PgConnection,
    tenant: TenantId,
    document: &ImportDocument,
    valid: &ValidDocument,
    parties: Parties<'_>,
) -> AppResult<Uuid> {
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO documents (organization_id, kind, status, client_id, locale, notes) \
         VALUES ($1, $2, $6, $3, \
         COALESCE($4, (SELECT document_locale FROM clients WHERE id = $3)), $5) RETURNING id",
    )
    .bind(tenant.as_uuid())
    .bind(document.kind.as_str())
    .bind(parties.client_id)
    .bind(valid.locale.map(|locale| locale.as_str()))
    .bind(&valid.notes)
    .bind(DocumentStatus::Draft.as_str())
    .fetch_one(&mut *conn)
    .await
    .map_err(DbError::from)?;
    insert_lines(&mut *conn, tenant, id, &valid.lines).await?;
    finalize(conn, id, document, valid, parties).await?;
    Ok(id)
}

async fn finalize(
    conn: &mut PgConnection,
    id: Uuid,
    document: &ImportDocument,
    valid: &ValidDocument,
    parties: Parties<'_>,
) -> AppResult<()> {
    let frozen = freeze(&mut *conn, id).await?;
    sqlx::query(
        "UPDATE documents SET status = $13, number = $2, issue_date = $3::date, \
         due_date = $4::date, valid_until = $5::date, seller = $6::jsonb, buyer = $7::jsonb, \
         source_status = $8, source_tax_exclusive = $9, source_vat_total = $10, \
         source_payable = $11, frozen_totals = $12 WHERE id = $1",
    )
    .bind(id)
    .bind(&document.number)
    .bind(&document.issue_date)
    .bind(&document.due_date)
    .bind(&document.valid_until)
    .bind(parties.seller)
    .bind(parties.buyer)
    .bind(&document.source_status)
    .bind(valid.source_totals.map(|amounts| amounts[0]))
    .bind(valid.source_totals.map(|amounts| amounts[1]))
    .bind(valid.source_totals.map(|amounts| amounts[2]))
    .bind(frozen)
    .bind(DocumentStatus::Imported.as_str())
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

struct Opening {
    document_id: Uuid,
    amount: Decimal,
    paid_on: Date,
    created_by: UserId,
}

async fn insert_opening_balance(
    conn: &mut PgConnection,
    tenant: TenantId,
    opening: Opening,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO payments (organization_id, document_id, amount, paid_on, method, \
         reference, note, created_by) VALUES ($1, $2, $3, $4::date, $5, NULL, $6, $7)",
    )
    .bind(tenant.as_uuid())
    .bind(opening.document_id)
    .bind(opening.amount)
    .bind(opening.paid_on.to_string())
    .bind(OPENING_BALANCE)
    .bind(OPENING_BALANCE_NOTE)
    .bind(opening.created_by.as_uuid())
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

async fn store_run(conn: &mut PgConnection, tenant: TenantId, result: &Value) -> AppResult<Uuid> {
    let id = sqlx::query_scalar(
        "INSERT INTO import_runs (organization_id, source, report) \
         VALUES ($1, $2->>'source', $2) RETURNING id",
    )
    .bind(tenant.as_uuid())
    .bind(result)
    .fetch_one(conn)
    .await
    .map_err(DbError::from)?;
    Ok(id)
}

impl Command for CommitImport {
    const NAME: &'static str = "imports.commit";
    const PERMISSION: Permission = Permission::OrgManage;
    type Output = ImportResult;

    fn audit_input(&self) -> Value {
        json!({
            "source": self.source,
            "clients": self.batch.clients.len(),
            "documents": self.batch.documents.len(),
        })
    }

    fn audit_output(output: &ImportResult) -> Option<Value> {
        Some(json!({ "run_id": output.run_id, "counts": output.report.counts }))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<ImportResult> {
        let tenant = ctx.tenant();
        let user = ctx.actor().user_id;
        let source = self.source;
        let prepared = prepare(ctx.conn(), tenant, source, &self.batch).await?;
        if prepared.report.counts.has_errors() {
            return Err(import_has_errors());
        }
        let mut report = prepared.report;
        let mut client_ids = prepared.client_refs;
        for (client, plan) in self.batch.clients.iter().zip(report.clients.iter_mut()) {
            if plan.action == Action::Create {
                let input = client_input(&lenient(client).0);
                plan.target_id = Some(CreateClient { input }.run(ctx).await?.id);
            }
            let target_id = plan.target_id.ok_or_else(unplanned)?;
            if plan.action != Action::AlreadyImported {
                let kind = RecordKind::Client;
                let entry = Ref {
                    source,
                    kind,
                    external_id: &client.external_id,
                    target_id,
                };
                record_ref(ctx.conn(), tenant, entry).await?;
            }
            client_ids.insert(client.external_id.clone(), target_id);
        }
        let conn = ctx.conn();
        let paid_on = today(&mut *conn).await?;
        let seller = to_json(&seller(&load_profile(&mut *conn).await?))?;
        let mut buyers: HashMap<Uuid, String> = HashMap::new();
        let planned = self.batch.documents.iter().zip(&prepared.valid);
        for ((document, valid), plan) in planned.zip(report.documents.iter_mut()) {
            let Some(valid) = valid else {
                continue;
            };
            let client_id = *client_ids
                .get(&document.client_external_id)
                .ok_or_else(unplanned)?;
            let buyer = match buyers.entry(client_id) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let row = load_client(&mut *conn, client_id).await?;
                    entry.insert(to_json(&buyer(&row))?)
                }
            };
            let parties = Parties {
                client_id,
                seller: &seller,
                buyer,
            };
            let id = insert_document(&mut *conn, tenant, document, valid, parties).await?;
            let kind = RecordKind::Document;
            let entry = Ref {
                source,
                kind,
                external_id: &document.external_id,
                target_id: id,
            };
            record_ref(&mut *conn, tenant, entry).await?;
            if let Some(amount) = opening_balance(valid) {
                let opening = Opening {
                    document_id: id,
                    amount,
                    paid_on,
                    created_by: user,
                };
                insert_opening_balance(&mut *conn, tenant, opening).await?;
            }
            plan.target_id = Some(id);
        }
        apply(&mut *conn, tenant, &report.counters).await?;
        let run_id = store_run(conn, tenant, &json!(report)).await?;
        Ok(ImportResult { run_id, report })
    }
}
