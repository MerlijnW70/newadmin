use commands::{Command, CommandCtx};
use db::DbError;
use kernel::codes::INVALID_LENGTH;
use kernel::{AppError, AppResult, FieldError, Permission, TenantId};
use serde::{Deserialize, Serialize};
use sqlx::types::Uuid;
use utoipa::ToSchema;

pub const MAX_NAME_CHARS: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameOrganization {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct RenamedOrganization {
    pub id: TenantId,
    pub name: String,
    pub slug: String,
}

pub fn valid_name(name: &str) -> AppResult<String> {
    let trimmed = name.trim();
    if (1..=MAX_NAME_CHARS).contains(&trimmed.chars().count()) {
        return Ok(trimmed.to_string());
    }
    Err(AppError::Validation {
        fields: vec![FieldError {
            field: "name".into(),
            code: INVALID_LENGTH,
            detail: None,
            message: "Organization name must be 1 to 120 characters".into(),
        }],
    })
}

impl Command for RenameOrganization {
    const NAME: &'static str = "org.rename";
    const PERMISSION: Permission = Permission::OrgManage;
    type Output = RenamedOrganization;

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<RenamedOrganization> {
        let name = valid_name(&self.name)?;
        let tenant = ctx.tenant();
        let row: Option<(Uuid, String, String)> = sqlx::query_as(
            "UPDATE organizations SET name = $1 WHERE id = $2 RETURNING id, name, slug::text",
        )
        .bind(name)
        .bind(tenant.as_uuid())
        .fetch_optional(ctx.conn())
        .await
        .map_err(DbError::from)?;
        let (id, name, slug) = row.ok_or(AppError::NotFound)?;
        Ok(RenamedOrganization {
            id: TenantId::from_uuid(id),
            name,
            slug,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kernel::codes::INVALID_LENGTH;

    fn invalid() -> AppResult<String> {
        Err(AppError::Validation {
            fields: vec![FieldError {
                field: "name".into(),
                code: INVALID_LENGTH,
                detail: None,
                message: "Organization name must be 1 to 120 characters".into(),
            }],
        })
    }

    #[test]
    fn names_are_trimmed() {
        assert_eq!(valid_name("  Acme BV \t"), Ok("Acme BV".to_string()));
        assert_eq!(valid_name("A"), Ok("A".to_string()));
    }

    #[test]
    fn names_must_be_one_to_one_hundred_twenty_characters() {
        let longest = "é".repeat(MAX_NAME_CHARS);
        assert_eq!(valid_name(&longest), Ok(longest.clone()));
        let padded = format!(" {longest} ");
        assert_eq!(valid_name(&padded), Ok(longest));
        assert_eq!(valid_name(""), invalid());
        assert_eq!(valid_name("   "), invalid());
        assert_eq!(valid_name(&"x".repeat(MAX_NAME_CHARS + 1)), invalid());
    }

    #[test]
    fn command_metadata_is_fixed() {
        assert_eq!(RenameOrganization::NAME, "org.rename");
        assert_eq!(RenameOrganization::PERMISSION, Permission::OrgManage);
        let input = RenameOrganization { name: "N".into() }.audit_input();
        assert_eq!(input["name"], "N");
        assert_eq!(input.as_object().map(|fields| fields.len()), Some(1));
    }
}
