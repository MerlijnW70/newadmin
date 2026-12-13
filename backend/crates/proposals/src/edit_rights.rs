use commands::CommandCtx;
use db::DbError;
use kernel::{AppError, AppResult, Code, MembershipRole, UserId, role_allows};
use sqlx::types::Uuid;

use crate::policy::spec_of;

pub const PROPOSAL_NOT_YOURS: Code = Code::new("proposal_not_yours");

pub fn proposal_not_yours() -> AppError {
    AppError::Denied {
        code: PROPOSAL_NOT_YOURS,
    }
}

pub fn may_change(creator: UserId, actor: UserId, role: MembershipRole, tools: &[String]) -> bool {
    creator == actor
        || tools
            .iter()
            .all(|tool| spec_of(tool).is_some_and(|spec| role_allows(role, spec.permission)))
}

pub async fn ensure_may_change(ctx: &mut CommandCtx<'_>, id: Uuid) -> AppResult<()> {
    let creator: Option<Uuid> =
        sqlx::query_scalar("SELECT created_by FROM ai_proposals WHERE id = $1")
            .bind(id)
            .fetch_optional(ctx.conn())
            .await
            .map_err(DbError::from)?;
    let Some(creator) = creator else {
        return Ok(());
    };
    let tools: Vec<String> =
        sqlx::query_scalar("SELECT tool FROM ai_proposal_steps WHERE proposal_id = $1")
            .bind(id)
            .fetch_all(ctx.conn())
            .await
            .map_err(DbError::from)?;
    let actor = ctx.actor().user_id;
    if may_change(UserId::from_uuid(creator), actor, ctx.role(), &tools) {
        Ok(())
    } else {
        Err(proposal_not_yours())
    }
}
