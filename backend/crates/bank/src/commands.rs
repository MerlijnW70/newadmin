use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use commands::{Command, CommandCtx, DomainEvent, SubjectType, after_state, topics};
use db::DbError;
use kernel::{AppError, AppResult, Permission};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::camt::parse_camt053;
use crate::matcher::{auto_matchable, suggest};
use crate::model::{
    CamtError, ImportedStatements, OpenItem, ParsedStatement, ParsedTransaction, StatementSummary,
    invalid, plain, statement_already_imported,
};
use crate::query::open_items;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ImportStatement {
    pub xml_base64: String,
    #[serde(skip, default = "unread")]
    parsed: Parsed,
}

type Parsed = Result<Vec<ParsedStatement>, CamtError>;

fn unread() -> Parsed {
    Err(invalid("Document"))
}

fn parse(xml_base64: &str) -> Parsed {
    let bytes = STANDARD
        .decode(xml_base64)
        .map_err(|_| invalid("Document"))?;
    parse_camt053(&bytes)
}

impl ImportStatement {
    pub fn from_bytes(bytes: &[u8]) -> ImportStatement {
        ImportStatement {
            xml_base64: STANDARD.encode(bytes),
            parsed: parse_camt053(bytes),
        }
    }

    pub fn from_base64(text: &str) -> ImportStatement {
        ImportStatement {
            xml_base64: text.to_string(),
            parsed: parse(text),
        }
    }

    pub async fn read(bytes: &[u8]) -> AppResult<ImportStatement> {
        let owned = bytes.to_vec();
        let parsed = tokio::task::spawn_blocking(move || parse_camt053(&owned))
            .await
            .map_err(|error| AppError::Internal(format!("blocking task: {error}")))?;
        Ok(ImportStatement {
            xml_base64: STANDARD.encode(bytes),
            parsed,
        })
    }

    fn bytes(&self) -> Option<Vec<u8>> {
        STANDARD.decode(&self.xml_base64).ok()
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn cents(value: Option<i64>) -> Option<Decimal> {
    value.map(|cents| Decimal::new(cents, 2))
}

async fn already_imported(conn: &mut PgConnection, sha256: &str) -> AppResult<bool> {
    let found =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM bank_statements WHERE file_sha256 = $1)")
            .bind(sha256)
            .fetch_one(conn)
            .await
            .map_err(DbError::from)?;
    Ok(found)
}

async fn insert_transaction(
    conn: &mut PgConnection,
    (tenant, statement): (Uuid, Uuid),
    position: usize,
    tx: &ParsedTransaction,
) -> AppResult<()> {
    let position = i32::try_from(position + 1).map_err(|_| invalid("Ntry"))?;
    sqlx::query(
        "INSERT INTO bank_transactions (organization_id, statement_id, position, booking_date, \
         value_date, amount, counterparty_name, counterparty_iban, remittance, structured_ref, \
         end_to_end_id, bank_ref) \
         VALUES ($1, $2, $3, $4::date, $5::date, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(tenant)
    .bind(statement)
    .bind(position)
    .bind(&tx.booking_date)
    .bind(&tx.value_date)
    .bind(Decimal::new(tx.amount, 2))
    .bind(&tx.counterparty_name)
    .bind(&tx.counterparty_iban)
    .bind(&tx.remittance)
    .bind(&tx.structured_ref)
    .bind(&tx.end_to_end_id)
    .bind(&tx.bank_ref)
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

async fn insert_statement(
    conn: &mut PgConnection,
    (tenant, user): (Uuid, Uuid),
    sha256: &str,
    statement: &ParsedStatement,
    open: &[OpenItem],
) -> AppResult<StatementSummary> {
    let id: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO bank_statements (organization_id, account_iban, statement_ref, from_date, \
         to_date, opening_balance, closing_balance, file_sha256, imported_by) \
         VALUES ($1, $2, $3, $4::date, $5::date, $6, $7, $8, $9) \
         ON CONFLICT (organization_id, account_iban, statement_ref) DO NOTHING RETURNING id",
    )
    .bind(tenant)
    .bind(&statement.account_iban)
    .bind(&statement.statement_ref)
    .bind(&statement.from_date)
    .bind(&statement.to_date)
    .bind(cents(statement.opening_balance))
    .bind(cents(statement.closing_balance))
    .bind(sha256)
    .bind(user)
    .fetch_optional(&mut *conn)
    .await
    .map_err(DbError::from)?;
    let id = id.ok_or_else(statement_already_imported)?;
    let mut exact_matches = 0;
    for (position, tx) in statement.transactions.iter().enumerate() {
        insert_transaction(&mut *conn, (tenant, id), position, tx).await?;
        if auto_matchable(&suggest(&tx.facts(), open)) {
            exact_matches += 1;
        }
    }
    Ok(StatementSummary {
        id,
        account_iban: statement.account_iban.clone(),
        statement_ref: statement.statement_ref.clone(),
        from_date: statement.from_date.clone(),
        to_date: statement.to_date.clone(),
        opening_balance: statement.opening_balance.map(plain),
        closing_balance: statement.closing_balance.map(plain),
        transactions: statement.transactions.len(),
        exact_matches,
    })
}

impl Command for ImportStatement {
    const NAME: &'static str = "bank.import_statement";
    const PERMISSION: Permission = Permission::InvoicesIssue;
    type Output = ImportedStatements;

    fn audit_input(&self) -> Value {
        let bytes = self.bytes().unwrap_or_default();
        json!({ "sha256": sha256_hex(&bytes), "bytes": bytes.len() })
    }

    fn audit_output(output: &ImportedStatements) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &ImportedStatements) -> Option<(SubjectType, Uuid)> {
        let first = output.statements.first()?;
        Some((SubjectType::BankStatement, first.id))
    }

    fn events(output: &ImportedStatements) -> Vec<DomainEvent> {
        output
            .statements
            .iter()
            .map(|statement| DomainEvent {
                topic: topics::BANK_STATEMENT_IMPORTED,
                subject: Some((SubjectType::BankStatement, statement.id)),
                payload: json!({
                    "statement_id": statement.id,
                    "transaction_count": statement.transactions,
                }),
            })
            .collect()
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<ImportedStatements> {
        let bytes = self.bytes().ok_or_else(|| invalid("Document"))?;
        let parsed = self.parsed?;
        let sha256 = sha256_hex(&bytes);
        let owner = (ctx.tenant().as_uuid(), ctx.actor().user_id.as_uuid());
        let conn = ctx.conn();
        if already_imported(&mut *conn, &sha256).await? {
            return Err(statement_already_imported());
        }
        let open = open_items(&mut *conn).await?;
        let mut statements = Vec::new();
        for statement in &parsed {
            let summary = insert_statement(&mut *conn, owner, &sha256, statement, &open).await?;
            statements.push(summary);
        }
        Ok(ImportedStatements { statements })
    }
}
