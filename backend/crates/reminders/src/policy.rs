use commands::{Command, CommandCtx, after_state};
use db::{Db, DbError};
use kernel::Code;
use kernel::{ActorKind, AppError, AppResult, FieldError, Permission, TenantId, UserId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

pub const STALE_NOUN: &str = "reminder policy";

pub const UPDATE_POLICY: &str = "reminders.update_policy";
pub const AUTO_SEND_HUMAN_ONLY: Code = Code::new("reminders_auto_send_human_only");
pub use kernel::codes::INVALID_RANGE;
pub use kernel::codes::REAUTH_REQUIRED;
pub use kernel::codes::STALE_VERSION;
pub const MAX_LEVEL_DAYS: i32 = 365;
pub const MIN_GAP_DAYS: i32 = 1;
pub const MAX_GAP_DAYS: i32 = 60;

const COLUMNS: &str = "enabled, level1_days, level2_days, level3_days, min_gap_days, auto_send, \
     auto_send_by, \
     to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS updated_at, \
     version";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct ReminderPolicy {
    pub enabled: bool,
    pub level1_days: i32,
    pub level2_days: i32,
    pub level3_days: i32,
    pub min_gap_days: i32,
    pub auto_send: bool,
    #[schema(value_type = Option<Uuid>)]
    pub auto_send_by: Option<Uuid>,
    #[schema(format = DateTime)]
    pub updated_at: String,
    pub version: i32,
}

impl ReminderPolicy {
    pub fn level_days(&self, level: i32) -> Option<i32> {
        match level {
            1 => Some(self.level1_days),
            2 => Some(self.level2_days),
            3 => Some(self.level3_days),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PolicyInput {
    pub expected_version: i32,
    pub enabled: bool,
    pub level1_days: i32,
    pub level2_days: i32,
    pub level3_days: i32,
    pub min_gap_days: i32,
    pub auto_send: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UpdatePolicy {
    pub input: PolicyInput,
    pub recent_auth: bool,
}

pub async fn load_policy(conn: &mut PgConnection, tenant: TenantId) -> AppResult<ReminderPolicy> {
    sqlx::query(
        "INSERT INTO reminder_policies (tenant_id) VALUES ($1) ON CONFLICT (tenant_id) DO NOTHING",
    )
    .bind(tenant.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(DbError::from)?;
    let sql = format!("SELECT {COLUMNS} FROM reminder_policies WHERE tenant_id = $1");
    let policy = sqlx::query_as(&sql)
        .bind(tenant.as_uuid())
        .fetch_one(conn)
        .await
        .map_err(DbError::from)?;
    Ok(policy)
}

pub async fn get_policy(db: &Db, tenant: TenantId) -> AppResult<ReminderPolicy> {
    let mut tx = db.tenant_tx(tenant).await?;
    let policy = load_policy(tx.conn(), tenant).await?;
    tx.commit().await?;
    Ok(policy)
}

pub fn validate_policy(input: &PolicyInput) -> AppResult<()> {
    let mut errors = Vec::new();
    if input.level1_days < 1 {
        errors.push(FieldError::new(
            "level1_days",
            INVALID_RANGE,
            "Level 1 must be at least 1 day",
        ));
    }
    if input.level2_days <= input.level1_days {
        errors.push(FieldError::new(
            "level2_days",
            INVALID_RANGE,
            "Level 2 must come after level 1",
        ));
    }
    if input.level3_days <= input.level2_days {
        errors.push(FieldError::new(
            "level3_days",
            INVALID_RANGE,
            "Level 3 must come after level 2",
        ));
    }
    if input.level3_days > MAX_LEVEL_DAYS {
        errors.push(FieldError::new(
            "level3_days",
            INVALID_RANGE,
            "Level 3 must be at most 365 days",
        ));
    }
    if !(MIN_GAP_DAYS..=MAX_GAP_DAYS).contains(&input.min_gap_days) {
        errors.push(FieldError::new(
            "min_gap_days",
            INVALID_RANGE,
            "The gap must be 1 to 60 days",
        ));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(AppError::Validation { fields: errors })
    }
}

pub fn auto_send_by(
    current: &ReminderPolicy,
    update: &UpdatePolicy,
    actor: (ActorKind, UserId),
) -> AppResult<Option<Uuid>> {
    if !update.input.auto_send {
        return Ok(None);
    }
    if current.auto_send {
        return Ok(current.auto_send_by);
    }
    let (kind, user) = actor;
    if kind != ActorKind::Human {
        return Err(AppError::Denied {
            code: AUTO_SEND_HUMAN_ONLY,
        });
    }
    if !update.recent_auth {
        return Err(AppError::Denied {
            code: REAUTH_REQUIRED,
        });
    }
    Ok(Some(user.as_uuid()))
}

impl Command for UpdatePolicy {
    const NAME: &'static str = UPDATE_POLICY;
    const PERMISSION: Permission = Permission::OrgManage;
    type Output = ReminderPolicy;

    fn audit_output(output: &ReminderPolicy) -> Option<Value> {
        after_state(output)
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<ReminderPolicy> {
        validate_policy(&self.input)?;
        let tenant = ctx.tenant();
        let actor = ctx.actor();
        let current = load_policy(ctx.conn(), tenant).await?;
        if current.version != self.input.expected_version {
            return Err(AppError::stale_version(STALE_NOUN));
        }
        let by = auto_send_by(&current, &self, (actor.kind, actor.user_id))?;
        let input = &self.input;
        let sql = format!(
            "UPDATE reminder_policies SET enabled = $2, level1_days = $3, level2_days = $4, \
             level3_days = $5, min_gap_days = $6, auto_send = $7, auto_send_by = $8, \
             updated_at = now(), version = version + 1 \
             WHERE tenant_id = $1 AND version = $9 RETURNING {COLUMNS}"
        );
        let updated: Option<ReminderPolicy> = sqlx::query_as(&sql)
            .bind(tenant.as_uuid())
            .bind(input.enabled)
            .bind(input.level1_days)
            .bind(input.level2_days)
            .bind(input.level3_days)
            .bind(input.min_gap_days)
            .bind(input.auto_send)
            .bind(by)
            .bind(input.expected_version)
            .fetch_optional(ctx.conn())
            .await
            .map_err(DbError::from)?;
        updated.ok_or_else(|| AppError::stale_version(STALE_NOUN))
    }
}
