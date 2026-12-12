use agents::{AgentScope, CreateOauthGrant};
use auth::Token;
use commands::{Batch, Command};
use config::{OauthIssuer, OauthSettings};
use db::{Db, DbError, SystemTx};
use kernel::codes::SCOPES_INVALID;
use kernel::{Actor, ActorKind, AppError, AppResult, FieldError, MembershipRole, TenantId, UserId};
use serde_json::Value;
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::authorize::{StoredRequest, error_redirect, parse_stored};
use crate::clients::find_client;
use crate::redirect::with_params;
use crate::{OauthError, request_expired};

pub const CODE_TTL_SECS: i32 = 60;

const ACCESS_DENIED: OauthError =
    OauthError::new("access_denied", "The user denied the authorization request");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub user: UserId,
    pub organization: TenantId,
    pub scopes: Option<Vec<String>>,
    pub tool_allowlist: Option<Vec<String>>,
}

async fn claim<'a>(db: &'a Db, id: Uuid) -> AppResult<(SystemTx<'a>, StoredRequest)> {
    let mut tx = db.system_tx().await?;
    let params: Option<Value> = sqlx::query_scalar(
        "DELETE FROM oauth_requests WHERE id = $1 AND expires_at > now() RETURNING params",
    )
    .bind(id)
    .fetch_optional(tx.conn())
    .await
    .map_err(DbError::from)?;
    let request = parse_stored(params.ok_or_else(request_expired)?)?;
    Ok((tx, request))
}

async fn role_in(db: &Db, tenant: TenantId, user: UserId) -> AppResult<MembershipRole> {
    let mut tx = db.tenant_tx(tenant).await?;
    let role: Option<String> = sqlx::query_scalar(
        "SELECT role FROM memberships WHERE organization_id = $1 AND user_id = $2",
    )
    .bind(tenant.as_uuid())
    .bind(user.as_uuid())
    .fetch_optional(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    role.ok_or(AppError::Forbidden)?.parse()
}

pub fn chosen_scopes(
    requested: &[AgentScope],
    chosen: Option<&[String]>,
) -> AppResult<Vec<AgentScope>> {
    let Some(chosen) = chosen else {
        return Ok(requested.to_vec());
    };
    let picked: Option<Vec<AgentScope>> = chosen
        .iter()
        .map(|text| AgentScope::parse(text).filter(|scope| requested.contains(scope)))
        .collect();
    match picked {
        Some(scopes) if !scopes.is_empty() => Ok(scopes),
        _ => Err(AppError::Validation {
            fields: vec![FieldError {
                field: "scopes".into(),
                code: SCOPES_INVALID,
                detail: None,
                message: "Scopes must be a non-empty subset of the requested scopes".into(),
            }],
        }),
    }
}

async fn insert_code(
    conn: &mut PgConnection,
    code: &Token,
    grant: Uuid,
    request: &StoredRequest,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO oauth_codes (code_hash, client_id, grant_id, redirect_uri, code_challenge, \
         resource, expires_at) VALUES ($1, $2, $3, $4, $5, $6, now() + make_interval(secs => $7))",
    )
    .bind(code.hash().as_slice())
    .bind(&request.client_id)
    .bind(grant)
    .bind(&request.redirect_uri)
    .bind(&request.code_challenge)
    .bind(&request.resource)
    .bind(f64::from(CODE_TTL_SECS))
    .execute(conn)
    .await
    .map_err(DbError::from)?;
    Ok(())
}

async fn grant_and_code(
    db: &Db,
    (actor, tenant, role): (Actor, TenantId, MembershipRole),
    command: CreateOauthGrant,
    request: &StoredRequest,
) -> AppResult<Token> {
    let input = command.audit_input();
    let mut batch = Batch::begin(db, actor, tenant, role).await?;
    let code = Token::generate();
    let result = match batch.run(command).await {
        Ok(grant) => insert_code(batch.conn(), &code, grant.id, request).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(()) => {
            batch.commit().await?;
            Ok(code)
        }
        Err(error) => {
            batch.fail(CreateOauthGrant::NAME, &input, &error).await;
            Err(error)
        }
    }
}

pub async fn approve(
    db: &Db,
    (issuer, settings): (&OauthIssuer, &OauthSettings),
    id: Uuid,
    approval: Approval,
) -> AppResult<String> {
    let role = role_in(db, approval.organization, approval.user).await?;
    let (claimed, request) = claim(db, id).await?;
    let client = find_client(db, &request.client_id).await?;
    let client = client.ok_or_else(|| AppError::Internal("OAuth client missing".into()))?;
    let command = CreateOauthGrant {
        client_id: client.client_id,
        name: client.client_name,
        scopes: chosen_scopes(&request.scopes, approval.scopes.as_deref())?,
        tool_allowlist: approval.tool_allowlist,
        resource: request.resource.clone(),
        expires_in_days: i32::try_from(settings.grant_ttl_days)
            .map_err(|e| AppError::Internal(e.to_string()))?,
    };
    let actor = Actor {
        user_id: approval.user,
        kind: ActorKind::Human,
    };
    let code = grant_and_code(db, (actor, approval.organization, role), command, &request).await;
    let code = match code {
        Ok(code) => code,
        Err(error) => {
            claimed.rollback().await?;
            return Err(error);
        }
    };
    claimed.commit().await?;
    let params = [
        ("code", code.encode()),
        ("state", request.state),
        ("iss", issuer.issuer.clone()),
    ];
    let params: Vec<(&str, &str)> = params.iter().map(|(k, v)| (*k, v.as_str())).collect();
    Ok(with_params(&request.redirect_uri, &params))
}

pub async fn deny(db: &Db, issuer: &OauthIssuer, id: Uuid) -> AppResult<String> {
    let (claimed, request) = claim(db, id).await?;
    claimed.commit().await?;
    Ok(error_redirect(
        &request.redirect_uri,
        &ACCESS_DENIED,
        Some(&request.state),
        &issuer.issuer,
    ))
}
