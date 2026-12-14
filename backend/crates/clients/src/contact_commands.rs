use commands::{Command, CommandCtx, SubjectType, after_state};
use db::DbError;
use kernel::{AppError, AppResult, Permission};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::codes::PRIMARY_CONTACT_REQUIRED;
use crate::commands::already_archived;
use crate::contact::{CONTACT_COLUMNS, Contact, ContactInput, ValidContact};
use crate::contact_validate::validate_contact;

pub const CONTACT_NOUN: &str = "contact";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AddContact {
    pub client_id: Uuid,
    pub input: ContactInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateContact {
    pub id: Uuid,
    pub expected_version: i32,
    pub input: ContactInput,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RemoveContact {
    pub id: Uuid,
    pub expected_version: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MakePrimaryContact {
    pub id: Uuid,
    pub expected_version: i32,
}

pub fn primary_contact_required() -> AppError {
    AppError::Conflict {
        code: PRIMARY_CONTACT_REQUIRED,
        message: "Make another contact the primary contact first".into(),
    }
}

fn normalized(input: &ContactInput) -> Value {
    match validate_contact(input) {
        Ok(valid) => json!(valid),
        Err(_) => json!(input),
    }
}

fn checked(stored: Option<(i32, bool)>, expected: i32) -> AppResult<bool> {
    match stored {
        None => Err(AppError::NotFound),
        Some((version, _)) if version != expected => Err(AppError::stale_version(CONTACT_NOUN)),
        Some((_, primary)) => Ok(primary),
    }
}

async fn lock_client(conn: &mut PgConnection, client_id: Uuid) -> AppResult<bool> {
    let archived: Option<bool> =
        sqlx::query_scalar("SELECT archived_at IS NOT NULL FROM clients WHERE id = $1 FOR UPDATE")
            .bind(client_id)
            .fetch_optional(conn)
            .await
            .map_err(DbError::from)?;
    archived.ok_or(AppError::NotFound)
}

async fn lock_contact(conn: &mut PgConnection, id: Uuid, expected: i32) -> AppResult<(Uuid, bool)> {
    let client_id: Option<Uuid> =
        sqlx::query_scalar("SELECT client_id FROM client_contacts WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(DbError::from)?;
    let client_id = client_id.ok_or(AppError::NotFound)?;
    lock_client(&mut *conn, client_id).await?;
    let stored = sqlx::query_as("SELECT version, is_primary FROM client_contacts WHERE id = $1")
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(DbError::from)?;
    Ok((client_id, checked(stored, expected)?))
}

async fn others_exist(conn: &mut PgConnection, client_id: Uuid, id: Uuid) -> AppResult<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM client_contacts WHERE client_id = $1 AND id <> $2)";
    let found = sqlx::query_scalar(sql)
        .bind(client_id)
        .bind(id)
        .fetch_one(conn)
        .await
        .map_err(DbError::from)?;
    Ok(found)
}

async fn write(
    conn: &mut PgConnection,
    sql: &str,
    id: Uuid,
    valid: &ValidContact,
) -> AppResult<Contact> {
    let contact = sqlx::query_as(sql)
        .bind(id)
        .bind(&valid.name)
        .bind(&valid.job_title)
        .bind(&valid.email)
        .bind(&valid.phone)
        .bind(valid.receives_invoices)
        .bind(valid.receives_quotes)
        .bind(valid.receives_reminders)
        .fetch_one(conn)
        .await
        .map_err(DbError::from)?;
    Ok(contact)
}

impl Command for AddContact {
    const NAME: &'static str = "contacts.add";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = Contact;

    fn audit_output(output: &Contact) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Contact) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Client, output.client_id))
    }

    fn audit_input(&self) -> Value {
        json!({ "client_id": self.client_id, "input": normalized(&self.input) })
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Contact> {
        let valid = validate_contact(&self.input)?;
        let conn = ctx.conn();
        if lock_client(&mut *conn, self.client_id).await? {
            return Err(already_archived());
        }
        let sql = format!(
            "INSERT INTO client_contacts (client_id, name, job_title, email, phone, \
             receives_invoices, receives_quotes, receives_reminders, organization_id, is_primary) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, \
             (SELECT organization_id FROM clients WHERE id = $1), \
             NOT EXISTS (SELECT 1 FROM client_contacts WHERE client_id = $1)) \
             RETURNING {CONTACT_COLUMNS}"
        );
        write(conn, &sql, self.client_id, &valid).await
    }
}

impl Command for UpdateContact {
    const NAME: &'static str = "contacts.update";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = Contact;

    fn audit_output(output: &Contact) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Contact) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Client, output.client_id))
    }

    fn audit_input(&self) -> Value {
        json!({
            "id": self.id,
            "expected_version": self.expected_version,
            "input": normalized(&self.input),
        })
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Contact> {
        let valid = validate_contact(&self.input)?;
        let conn = ctx.conn();
        lock_contact(&mut *conn, self.id, self.expected_version).await?;
        let sql = format!(
            "UPDATE client_contacts SET name = $2, job_title = $3, email = $4, phone = $5, \
             receives_invoices = $6, receives_quotes = $7, receives_reminders = $8, \
             version = version + 1, updated_at = now() WHERE id = $1 RETURNING {CONTACT_COLUMNS}"
        );
        write(conn, &sql, self.id, &valid).await
    }
}

impl Command for RemoveContact {
    const NAME: &'static str = "contacts.remove";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = Contact;

    fn audit_output(output: &Contact) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Contact) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Client, output.client_id))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Contact> {
        let conn = ctx.conn();
        let (client_id, primary) = lock_contact(&mut *conn, self.id, self.expected_version).await?;
        if primary && others_exist(&mut *conn, client_id, self.id).await? {
            return Err(primary_contact_required());
        }
        let sql = format!("DELETE FROM client_contacts WHERE id = $1 RETURNING {CONTACT_COLUMNS}");
        let contact = sqlx::query_as(&sql)
            .bind(self.id)
            .fetch_one(conn)
            .await
            .map_err(DbError::from)?;
        Ok(contact)
    }
}

impl Command for MakePrimaryContact {
    const NAME: &'static str = "contacts.make_primary";
    const PERMISSION: Permission = Permission::ClientsWrite;
    type Output = Contact;

    fn audit_output(output: &Contact) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Contact) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Client, output.client_id))
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Contact> {
        let conn = ctx.conn();
        let (client_id, _) = lock_contact(&mut *conn, self.id, self.expected_version).await?;
        sqlx::query(
            "UPDATE client_contacts SET is_primary = false, version = version + 1, \
             updated_at = now() WHERE client_id = $1 AND is_primary AND id <> $2",
        )
        .bind(client_id)
        .bind(self.id)
        .execute(&mut *conn)
        .await
        .map_err(DbError::from)?;
        let sql = format!(
            "UPDATE client_contacts SET is_primary = true, version = version + 1, \
             updated_at = now() WHERE id = $1 RETURNING {CONTACT_COLUMNS}"
        );
        let contact = sqlx::query_as(&sql)
            .bind(self.id)
            .fetch_one(conn)
            .await
            .map_err(DbError::from)?;
        Ok(contact)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_metadata_is_fixed() {
        assert_eq!(AddContact::NAME, "contacts.add");
        assert_eq!(UpdateContact::NAME, "contacts.update");
        assert_eq!(RemoveContact::NAME, "contacts.remove");
        assert_eq!(MakePrimaryContact::NAME, "contacts.make_primary");
        for permission in [
            AddContact::PERMISSION,
            UpdateContact::PERMISSION,
            RemoveContact::PERMISSION,
            MakePrimaryContact::PERMISSION,
        ] {
            assert_eq!(permission, Permission::ClientsWrite);
        }
    }

    #[test]
    fn audit_input_holds_the_normalized_input() {
        let client_id = Uuid::from_u128(5);
        let raw = ContactInput {
            name: " Ann ".into(),
            email: Some(" Ann@Example.COM ".into()),
            receives_quotes: true,
            ..ContactInput::default()
        };
        let stored = json!({
            "name": "Ann",
            "job_title": null,
            "email": "ann@example.com",
            "phone": null,
            "receives_invoices": false,
            "receives_quotes": true,
            "receives_reminders": false,
        });
        let add = AddContact {
            client_id,
            input: raw.clone(),
        };
        let expected = json!({ "client_id": client_id.to_string(), "input": stored });
        assert_eq!(add.audit_input(), expected);
        let update = UpdateContact {
            id: client_id,
            expected_version: 3,
            input: raw,
        };
        let expected =
            json!({ "id": client_id.to_string(), "expected_version": 3, "input": stored });
        assert_eq!(update.audit_input(), expected);
        let bad = ContactInput {
            name: String::new(),
            ..ContactInput::default()
        };
        let add = AddContact {
            client_id,
            input: bad.clone(),
        };
        assert_eq!(add.audit_input()["input"], json!(bad));
    }

    #[test]
    fn versions_are_checked_before_the_primary_flag_is_read() {
        assert_eq!(checked(None, 1), Err(AppError::NotFound));
        let stale = Err(AppError::stale_version(CONTACT_NOUN));
        assert_eq!(checked(Some((2, true)), 1), stale);
        assert_eq!(checked(Some((0, false)), 1), stale);
        assert_eq!(checked(Some((1, true)), 1), Ok(true));
        assert_eq!(checked(Some((1, false)), 1), Ok(false));
        let error = primary_contact_required();
        assert_eq!(error.code(), "primary_contact_required");
        assert_eq!(error.status_code(), 409);
    }
}
