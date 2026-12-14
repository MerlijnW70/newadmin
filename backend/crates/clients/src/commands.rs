use commands::{Command, CommandCtx, SubjectType, after_state};
use db::DbError;
use kernel::{AppError, AppResult, Permission};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::Postgres;
use sqlx::postgres::PgArguments;
use sqlx::query::QueryAs;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::codes::{ALREADY_ARCHIVED, NOT_ARCHIVED};
use crate::contact_query::contacts_of;
use crate::model::{CLIENT_COLUMNS, Client, ClientInput, ClientRow, ValidClient};
use crate::validate::validate;

pub const STALE_NOUN: &str = "client";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreateClient {
    pub input: ClientInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateClient {
    pub id: Uuid,
    pub expected_version: i32,
    pub input: ClientInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ArchiveClient {
    pub id: Uuid,
    pub expected_version: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RestoreClient {
    pub id: Uuid,
    pub expected_version: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wanted {
    Any,
    Active,
    Archived,
}

type ClientQuery<'q> = QueryAs<'q, Postgres, ClientRow, PgArguments>;

pub fn already_archived() -> AppError {
    AppError::Conflict {
        code: ALREADY_ARCHIVED,
        message: "The client is already archived".into(),
    }
}

pub fn not_archived() -> AppError {
    AppError::Conflict {
        code: NOT_ARCHIVED,
        message: "The client is not archived".into(),
    }
}

fn normalized(input: &ClientInput) -> Value {
    match validate(input) {
        Ok(valid) => json!(valid),
        Err(_) => json!(input),
    }
}

fn refusal(stored: Option<(i32, bool)>, expected: i32, wanted: Wanted) -> AppError {
    match (stored, wanted) {
        (None, _) => AppError::NotFound,
        (Some((version, _)), _) if version != expected => AppError::stale_version(STALE_NOUN),
        (Some((_, true)), Wanted::Active) => already_archived(),
        (Some((_, false)), Wanted::Archived) => not_archived(),
        _ => AppError::stale_version(STALE_NOUN),
    }
}

fn bind_valid<'q>(query: ClientQuery<'q>, valid: &'q ValidClient) -> ClientQuery<'q> {
    query
        .bind(&valid.kind)
        .bind(&valid.name)
        .bind(&valid.email)
        .bind(&valid.phone)
        .bind(&valid.vat_number)
        .bind(&valid.coc_number)
        .bind(&valid.address.street)
        .bind(&valid.address.postal_code)
        .bind(&valid.address.city)
        .bind(&valid.address.country_code)
        .bind(valid.payment_term_days)
        .bind(&valid.notes)
        .bind(valid.document_locale.map(|locale| locale.as_str()))
}

async fn settle(
    conn: &mut PgConnection,
    id: Uuid,
    expected: i32,
    row: Option<ClientRow>,
    wanted: Wanted,
) -> AppResult<Client> {
    if let Some(row) = row {
        let mut client = Client::from(row);
        client.contacts = Some(contacts_of(conn, id).await?);
        return Ok(client);
    }
    let stored =
        sqlx::query_as("SELECT version, archived_at IS NOT NULL FROM clients WHERE id = $1")
            .bind(id)
            .fetch_optional(conn)
            .await
            .map_err(DbError::from)?;
    Err(refusal(stored, expected, wanted))
}

async fn transition(
    ctx: &mut CommandCtx<'_>,
    id: Uuid,
    expected: i32,
    archive: bool,
) -> AppResult<Client> {
    let (assign, state, wanted) = if archive {
        ("now()", "archived_at IS NULL", Wanted::Active)
    } else {
        ("NULL", "archived_at IS NOT NULL", Wanted::Archived)
    };
    let sql = format!(
        "UPDATE clients SET archived_at = {assign}, version = version + 1, updated_at = now() \
         WHERE id = $1 AND version = $2 AND {state} RETURNING {CLIENT_COLUMNS}"
    );
    let row = sqlx::query_as(&sql)
        .bind(id)
        .bind(expected)
        .fetch_optional(ctx.conn())
        .await
        .map_err(DbError::from)?;
    settle(ctx.conn(), id, expected, row, wanted).await
}

impl Command for CreateClient {
    const NAME: &'static str = "clients.create";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = Client;

    fn audit_output(output: &Client) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Client) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Client, output.id))
    }

    fn audit_input(&self) -> Value {
        json!({ "input": normalized(&self.input) })
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Client> {
        let valid = validate(&self.input)?;
        let sql = format!(
            "INSERT INTO clients (organization_id, kind, name, email, phone, vat_number, \
             coc_number, street, postal_code, city, country_code, payment_term_days, notes, \
             document_locale) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, \
             COALESCE($14, (SELECT default_locale FROM organizations WHERE id = $1))) \
             RETURNING {CLIENT_COLUMNS}"
        );
        let tenant = ctx.tenant();
        let query = sqlx::query_as(&sql).bind(tenant.as_uuid());
        let row: ClientRow = bind_valid(query, &valid)
            .fetch_one(ctx.conn())
            .await
            .map_err(DbError::from)?;
        let mut client = Client::from(row);
        client.contacts = Some(Vec::new());
        Ok(client)
    }
}

impl Command for UpdateClient {
    const NAME: &'static str = "clients.update";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = Client;

    fn audit_output(output: &Client) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Client) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Client, output.id))
    }

    fn audit_input(&self) -> Value {
        json!({
            "id": self.id,
            "expected_version": self.expected_version,
            "input": normalized(&self.input),
        })
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Client> {
        let valid = validate(&self.input)?;
        let sql = format!(
            "UPDATE clients SET kind = $3, name = $4, email = $5, phone = $6, vat_number = $7, \
             coc_number = $8, street = $9, postal_code = $10, city = $11, country_code = $12, \
             payment_term_days = $13, notes = $14, document_locale = COALESCE($15, \
             (SELECT default_locale FROM organizations WHERE id = clients.organization_id)), \
             version = version + 1, updated_at = now() \
             WHERE id = $1 AND version = $2 RETURNING {CLIENT_COLUMNS}"
        );
        let query = sqlx::query_as(&sql)
            .bind(self.id)
            .bind(self.expected_version);
        let row = bind_valid(query, &valid)
            .fetch_optional(ctx.conn())
            .await
            .map_err(DbError::from)?;
        settle(ctx.conn(), self.id, self.expected_version, row, Wanted::Any).await
    }
}

impl Command for ArchiveClient {
    const NAME: &'static str = "clients.archive";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = Client;

    fn audit_output(output: &Client) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Client) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Client, output.id))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Client> {
        transition(ctx, self.id, self.expected_version, true).await
    }
}

impl Command for RestoreClient {
    const NAME: &'static str = "clients.restore";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = Client;

    fn audit_output(output: &Client) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Client) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Client, output.id))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Client> {
        transition(ctx, self.id, self.expected_version, false).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AddressInput;

    fn input(vat: &str) -> ClientInput {
        ClientInput {
            kind: "company".into(),
            name: " Acme ".into(),
            email: Some(" Info@Example.NL ".into()),
            phone: None,
            vat_number: Some(vat.into()),
            coc_number: None,
            address: AddressInput::default(),
            payment_term_days: None,
            notes: None,
            document_locale: None,
        }
    }

    #[test]
    fn command_metadata_is_fixed() {
        assert_eq!(CreateClient::NAME, "clients.create");
        assert_eq!(UpdateClient::NAME, "clients.update");
        assert_eq!(ArchiveClient::NAME, "clients.archive");
        assert_eq!(RestoreClient::NAME, "clients.restore");
        for permission in [
            CreateClient::PERMISSION,
            UpdateClient::PERMISSION,
            ArchiveClient::PERMISSION,
            RestoreClient::PERMISSION,
        ] {
            assert_eq!(permission, Permission::ClientsWrite);
        }
    }

    #[test]
    fn audit_input_holds_the_normalized_input() {
        let stored = json!({
            "kind": "company",
            "name": "Acme",
            "email": "info@example.nl",
            "phone": null,
            "vat_number": "NL123456789B01",
            "coc_number": null,
            "address": { "street": null, "postal_code": null, "city": null, "country_code": "NL" },
            "payment_term_days": 30,
            "notes": null,
            "document_locale": null,
        });
        let create = CreateClient {
            input: input("nl123456789b01"),
        };
        assert_eq!(create.audit_input(), json!({ "input": stored }));
        let id = Uuid::from_u128(9);
        let update = UpdateClient {
            id,
            expected_version: 4,
            input: input("nl 1234.56.789.b01"),
        };
        let expected = json!({ "id": id.to_string(), "expected_version": 4, "input": stored });
        assert_eq!(update.audit_input(), expected);
        let raw = input("NL1");
        let create = CreateClient { input: raw.clone() };
        assert_eq!(create.audit_input(), json!({ "input": raw }));
        let archive = ArchiveClient {
            id,
            expected_version: 2,
        };
        let expected = json!({ "id": id.to_string(), "expected_version": 2 });
        assert_eq!(archive.audit_input(), expected);
        let restore = RestoreClient {
            id,
            expected_version: 2,
        };
        assert_eq!(restore.audit_input(), expected);
    }

    #[test]
    fn refusals_tell_missing_stale_and_wrong_state_apart() {
        let cases = [
            (None, Wanted::Any, "not_found"),
            (None, Wanted::Active, "not_found"),
            (Some((2, false)), Wanted::Any, "stale_version"),
            (Some((2, true)), Wanted::Active, "stale_version"),
            (Some((2, false)), Wanted::Archived, "stale_version"),
            (Some((1, true)), Wanted::Active, "already_archived"),
            (Some((1, false)), Wanted::Archived, "not_archived"),
            (Some((1, false)), Wanted::Active, "stale_version"),
            (Some((1, true)), Wanted::Archived, "stale_version"),
            (Some((1, true)), Wanted::Any, "stale_version"),
        ];
        for (stored, wanted, code) in cases {
            let error = refusal(stored, 1, wanted);
            assert_eq!(error.code(), code, "{stored:?} {wanted:?}");
        }
        assert_eq!(refusal(None, 1, Wanted::Any), AppError::NotFound);
        for error in [
            AppError::stale_version(STALE_NOUN),
            already_archived(),
            not_archived(),
        ] {
            assert_eq!(error.status_code(), 409);
        }
    }
}
