use db::{Db, DbError};
use kernel::{AppError, MembershipRole, TenantId, UserId};
use serde::{Serialize, Serializer};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccountUser {
    pub id: UserId,
    pub email: String,
    pub display_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccountOrganization {
    pub id: TenantId,
    pub name: String,
    pub slug: String,
    #[serde(serialize_with = "role_as_str")]
    pub role: MembershipRole,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Account {
    pub user: AccountUser,
    pub organizations: Vec<AccountOrganization>,
}

fn role_as_str<S: Serializer>(role: &MembershipRole, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(role.as_str())
}

type OrganizationRow = (Uuid, String, String, String);

pub async fn load_account(db: &Db, user: UserId) -> Result<Account, AppError> {
    let mut tx = db.system_tx().await?;
    let (email, display_name): (String, String) =
        sqlx::query_as("SELECT email::text, display_name FROM users WHERE id = $1")
            .bind(user.as_uuid())
            .fetch_one(tx.conn())
            .await
            .map_err(DbError::from)?;
    let rows: Vec<OrganizationRow> = sqlx::query_as(
        "SELECT o.id, o.name, o.slug::text, m.role FROM memberships m \
         JOIN organizations o ON o.id = m.organization_id \
         WHERE m.user_id = $1 ORDER BY m.created_at, o.id",
    )
    .bind(user.as_uuid())
    .fetch_all(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    let organizations = rows
        .into_iter()
        .map(|(id, name, slug, role)| {
            Ok(AccountOrganization {
                id: TenantId::from_uuid(id),
                name,
                slug,
                role: role.parse()?,
            })
        })
        .collect::<Result<Vec<_>, AppError>>()?;
    Ok(Account {
        user: AccountUser {
            id: user,
            email,
            display_name,
        },
        organizations,
    })
}
