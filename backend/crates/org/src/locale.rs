use commands::{Command, CommandCtx, PERMISSION_DENIED};
use db::DbError;
use kernel::{ActorKind, AppError, AppResult, Locale, Permission};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetUserLocale {
    pub locale: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
pub struct UserLocale {
    pub locale: Locale,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetDefaultLocale {
    pub locale: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
pub struct OrganizationLocale {
    pub default_locale: Locale,
}

fn updated(rows: u64) -> AppResult<()> {
    if rows == 0 {
        Err(AppError::NotFound)
    } else {
        Ok(())
    }
}

impl Command for SetUserLocale {
    const NAME: &'static str = "account.set_locale";
    const PERMISSION: Permission = Permission::AccountSelf;
    type Output = UserLocale;

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<UserLocale> {
        let actor = ctx.actor();
        if actor.kind != ActorKind::Human {
            return Err(AppError::Denied {
                code: PERMISSION_DENIED,
            });
        }
        let locale = Locale::parse_field(&self.locale, "locale")?;
        let result = sqlx::query("UPDATE users SET locale = $1 WHERE id = $2")
            .bind(locale.as_str())
            .bind(actor.user_id.as_uuid())
            .execute(ctx.conn())
            .await
            .map_err(DbError::from)?;
        updated(result.rows_affected())?;
        Ok(UserLocale { locale })
    }
}

impl Command for SetDefaultLocale {
    const NAME: &'static str = "org.set_default_locale";
    const PERMISSION: Permission = Permission::OrgManage;
    type Output = OrganizationLocale;

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<OrganizationLocale> {
        let default_locale = Locale::parse_field(&self.locale, "locale")?;
        let tenant = ctx.tenant();
        let result = sqlx::query("UPDATE organizations SET default_locale = $1 WHERE id = $2")
            .bind(default_locale.as_str())
            .bind(tenant.as_uuid())
            .execute(ctx.conn())
            .await
            .map_err(DbError::from)?;
        updated(result.rows_affected())?;
        Ok(OrganizationLocale { default_locale })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_metadata_is_fixed() {
        assert_eq!(SetUserLocale::NAME, "account.set_locale");
        assert_eq!(SetUserLocale::PERMISSION, Permission::AccountSelf);
        assert_eq!(SetDefaultLocale::NAME, "org.set_default_locale");
        assert_eq!(SetDefaultLocale::PERMISSION, Permission::OrgManage);
        let input = SetUserLocale {
            locale: "en".into(),
        }
        .audit_input();
        assert_eq!(input.to_string(), r#"{"locale":"en"}"#);
        let input = SetDefaultLocale {
            locale: "nl".into(),
        }
        .audit_input();
        assert_eq!(input.to_string(), r#"{"locale":"nl"}"#);
    }

    #[test]
    fn only_changed_rows_count_as_updated() {
        assert_eq!(updated(0), Err(AppError::NotFound));
        assert_eq!(updated(1), Ok(()));
        assert_eq!(updated(2), Ok(()));
    }
}
