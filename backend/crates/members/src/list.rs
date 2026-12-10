use db::{Db, DbError};
use kernel::{AppResult, MembershipRole, TenantId, UserId};
use serde::{Serialize, Serializer};
use sqlx::PgConnection;
use sqlx::types::Uuid;

pub(crate) const MEMBER_SELECT: &str = "SELECT m.user_id, u.email::text, u.display_name, m.role, \
     to_char(m.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') \
     FROM memberships m JOIN users u ON u.id = m.user_id WHERE m.organization_id = $1";

pub(crate) const INVITATION_COLUMNS: &str = "id, email::text, role, invited_by, \
     to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), \
     to_char(expires_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')";

pub(crate) const PENDING: &str =
    "accepted_at IS NULL AND revoked_at IS NULL AND expires_at > now()";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Member {
    pub user_id: UserId,
    pub email: String,
    pub display_name: String,
    #[serde(serialize_with = "role_name")]
    pub role: MembershipRole,
    pub joined_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Invitation {
    pub id: Uuid,
    pub email: String,
    #[serde(serialize_with = "role_name")]
    pub role: MembershipRole,
    pub invited_by: Option<UserId>,
    pub created_at: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Done {}

pub(crate) type MemberRow = (Uuid, String, String, String, String);
pub(crate) type InvitationRow = (Uuid, String, String, Option<Uuid>, String, String);

pub(crate) fn role_name<S: Serializer>(role: &MembershipRole, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(role.as_str())
}

pub(crate) fn member(row: MemberRow) -> AppResult<Member> {
    let (user_id, email, display_name, role, joined_at) = row;
    Ok(Member {
        user_id: UserId::from_uuid(user_id),
        email,
        display_name,
        role: role.parse()?,
        joined_at,
    })
}

pub(crate) fn invitation(row: InvitationRow) -> AppResult<Invitation> {
    let (id, email, role, invited_by, created_at, expires_at) = row;
    Ok(Invitation {
        id,
        email,
        role: role.parse()?,
        invited_by: invited_by.map(UserId::from_uuid),
        created_at,
        expires_at,
    })
}

pub(crate) async fn find_member(
    conn: &mut PgConnection,
    tenant: TenantId,
    user: UserId,
) -> AppResult<Option<Member>> {
    let sql = format!("{MEMBER_SELECT} AND m.user_id = $2");
    let row: Option<MemberRow> = sqlx::query_as(&sql)
        .bind(tenant.as_uuid())
        .bind(user.as_uuid())
        .fetch_optional(conn)
        .await
        .map_err(DbError::from)?;
    row.map(member).transpose()
}

pub async fn list_members(db: &Db, tenant: TenantId) -> AppResult<Vec<Member>> {
    let mut tx = db.tenant_tx(tenant).await?;
    let sql = format!("{MEMBER_SELECT} ORDER BY m.created_at, m.user_id");
    let rows: Vec<MemberRow> = sqlx::query_as(&sql)
        .bind(tenant.as_uuid())
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    rows.into_iter().map(member).collect()
}

pub async fn list_invitations(db: &Db, tenant: TenantId) -> AppResult<Vec<Invitation>> {
    let mut tx = db.tenant_tx(tenant).await?;
    let sql = format!(
        "SELECT {INVITATION_COLUMNS} FROM invitations WHERE organization_id = $1 AND {PENDING} \
         ORDER BY created_at DESC, id DESC"
    );
    let rows: Vec<InvitationRow> = sqlx::query_as(&sql)
        .bind(tenant.as_uuid())
        .fetch_all(tx.conn())
        .await
        .map_err(DbError::from)?;
    tx.commit().await?;
    rows.into_iter().map(invitation).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kernel::AppError;
    use serde_json::json;

    #[test]
    fn rows_become_members_with_named_roles() {
        let user = Uuid::from_u128(5);
        let row = (
            user,
            "a@b.nl".to_string(),
            "Ann".to_string(),
            "bookkeeper".to_string(),
            "2026-01-02T03:04:05.000006Z".to_string(),
        );
        let found = member(row).unwrap();
        assert_eq!(
            serde_json::to_value(&found).unwrap(),
            json!({
                "user_id": user.to_string(),
                "email": "a@b.nl",
                "display_name": "Ann",
                "role": "bookkeeper",
                "joined_at": "2026-01-02T03:04:05.000006Z",
            })
        );
        assert_eq!(found.role, MembershipRole::Bookkeeper);
    }

    #[test]
    fn rows_become_invitations_with_named_roles() {
        let id = Uuid::from_u128(8);
        let by = Uuid::from_u128(9);
        let row = (
            id,
            "c@d.nl".to_string(),
            "readonly".to_string(),
            Some(by),
            "c".to_string(),
            "e".to_string(),
        );
        let found = invitation(row).unwrap();
        assert_eq!(
            serde_json::to_value(&found).unwrap(),
            json!({
                "id": id.to_string(),
                "email": "c@d.nl",
                "role": "readonly",
                "invited_by": by.to_string(),
                "created_at": "c",
                "expires_at": "e",
            })
        );
        assert_eq!(found.invited_by, Some(UserId::from_uuid(by)));
        let row = (
            id,
            "c@d.nl".into(),
            "admin".into(),
            None,
            "c".into(),
            "e".into(),
        );
        assert_eq!(invitation(row).unwrap().invited_by, None);
        assert_eq!(serde_json::to_value(Done {}).unwrap(), json!({}));
    }

    #[test]
    fn unknown_stored_roles_are_errors() {
        let row = (Uuid::nil(), "a".into(), "b".into(), "x".into(), "t".into());
        assert!(matches!(member(row), Err(AppError::BadRequest { .. })));
        let row = (
            Uuid::nil(),
            "a".into(),
            "x".into(),
            None,
            "c".into(),
            "e".into(),
        );
        assert!(matches!(invitation(row), Err(AppError::BadRequest { .. })));
    }
}
