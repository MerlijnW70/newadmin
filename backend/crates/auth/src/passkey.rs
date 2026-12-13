use config::WebauthnSettings;
use db::{Db, DbError};
use kernel::Code;
use kernel::codes::INVALID_LENGTH;
use kernel::{AppError, FieldError, UserId};
use serde::Serialize;
use serde_json::Value;
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;
use webauthn_rs::prelude::{
    CreationChallengeResponse, CredentialID, Passkey, PasskeyRegistration,
    RegisterPublicKeyCredential, Url,
};
use webauthn_rs::{Webauthn, WebauthnBuilder};
use webauthn_rs_proto::ResidentKeyRequirement;

use crate::ceremony::{CeremonyKind, store, take};
use crate::codes::{
    CEREMONY_INVALID, PASSKEY_EXISTS, PASSKEY_INVALID, PASSKEY_LIMIT, PASSKEYS_UNAVAILABLE,
};
use crate::events::{EventContext, EventKind, record_event};
use crate::token::Token;

pub const MAX_PASSKEYS: i64 = 20;
pub const MAX_PASSKEY_NAME_CHARS: usize = 60;

const STAMP: &str = "'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema, sqlx::FromRow)]
pub struct PasskeyView {
    pub id: Uuid,
    pub name: String,
    #[schema(format = DateTime)]
    pub created_at: String,
    #[schema(format = DateTime)]
    pub last_used_at: Option<String>,
}

pub fn unavailable() -> AppError {
    AppError::ServiceUnavailable {
        code: PASSKEYS_UNAVAILABLE,
    }
}

pub fn ceremony_invalid() -> AppError {
    AppError::BadRequest {
        code: CEREMONY_INVALID,
        message: "The passkey request has expired or was already used".into(),
    }
}

fn invalid(field: &str, code: Code, message: &str) -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field: field.into(),
            code,
            detail: None,
            message: message.into(),
        }],
    }
}

pub fn passkey_invalid() -> AppError {
    invalid(
        "credential",
        PASSKEY_INVALID,
        "The passkey could not be verified",
    )
}

fn conflict(code: Code, message: &str) -> AppError {
    AppError::Conflict {
        code,
        message: message.into(),
    }
}

pub fn valid_name(name: &str) -> Result<String, AppError> {
    let trimmed = name.trim();
    if (1..=MAX_PASSKEY_NAME_CHARS).contains(&trimmed.chars().count()) {
        return Ok(trimmed.to_string());
    }
    Err(invalid(
        "name",
        INVALID_LENGTH,
        "Passkey name must be 1 to 60 characters",
    ))
}

pub(crate) fn internal(error: impl std::fmt::Display) -> AppError {
    AppError::Internal(format!("passkey: {error}"))
}

pub(crate) fn relying_party(settings: Option<&WebauthnSettings>) -> Result<Webauthn, AppError> {
    let settings = settings.ok_or_else(unavailable)?;
    let origin = Url::parse(&settings.origin).map_err(internal)?;
    WebauthnBuilder::new(&settings.rp_id, &origin)
        .map_err(internal)?
        .rp_name(&settings.rp_name)
        .build()
        .map_err(internal)
}

pub(crate) fn require_resident_key(challenge: &mut CreationChallengeResponse) {
    if let Some(selection) = challenge.public_key.authenticator_selection.as_mut() {
        selection.require_resident_key = true;
        selection.resident_key = Some(ResidentKeyRequirement::Required);
    }
}

pub(crate) async fn stored_passkeys(
    conn: &mut PgConnection,
    user: UserId,
) -> Result<Vec<Passkey>, AppError> {
    let rows: Vec<Value> =
        sqlx::query_scalar("SELECT passkey FROM passkeys WHERE user_id = $1 ORDER BY seq, id")
            .bind(user.as_uuid())
            .fetch_all(conn)
            .await
            .map_err(DbError::from)?;
    rows.into_iter()
        .map(serde_json::from_value)
        .collect::<Result<Vec<Passkey>, _>>()
        .map_err(internal)
}

async fn credential_ids(
    conn: &mut PgConnection,
    user: UserId,
) -> Result<Vec<CredentialID>, AppError> {
    let ids: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT credential_id FROM passkeys WHERE user_id = $1 ORDER BY seq, id",
    )
    .bind(user.as_uuid())
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    Ok(ids.into_iter().map(CredentialID::from).collect())
}

fn columns() -> String {
    let stamp = |column: &str| format!("to_char({column} AT TIME ZONE 'UTC', {STAMP}) AS {column}");
    format!(
        "id, name, {}, {}",
        stamp("created_at"),
        stamp("last_used_at")
    )
}

async fn profile(conn: &mut PgConnection, user: UserId) -> Result<(String, String), AppError> {
    sqlx::query_as("SELECT email::text, display_name FROM users WHERE id = $1")
        .bind(user.as_uuid())
        .fetch_optional(conn)
        .await
        .map_err(DbError::from)?
        .ok_or(AppError::Unauthorized)
}

async fn count(conn: &mut PgConnection, user: UserId) -> Result<i64, AppError> {
    let total = sqlx::query_scalar("SELECT count(*) FROM passkeys WHERE user_id = $1")
        .bind(user.as_uuid())
        .fetch_one(conn)
        .await
        .map_err(DbError::from)?;
    Ok(total)
}

fn limit_reached() -> AppError {
    conflict(PASSKEY_LIMIT, "The maximum number of passkeys is reached")
}

pub async fn start_registration(
    db: &Db,
    settings: Option<&WebauthnSettings>,
    user: UserId,
) -> Result<(Token, CreationChallengeResponse), AppError> {
    let webauthn = relying_party(settings)?;
    let mut tx = db.system_tx().await?;
    let (email, display_name) = profile(tx.conn(), user).await?;
    let exclude = credential_ids(tx.conn(), user).await?;
    if exclude.len() as i64 >= MAX_PASSKEYS {
        return Err(limit_reached());
    }
    let (mut challenge, state) = webauthn
        .start_passkey_registration(user.as_uuid(), &email, &display_name, Some(exclude))
        .map_err(internal)?;
    require_resident_key(&mut challenge);
    let state = serde_json::to_value(&state).map_err(internal)?;
    let token = store(tx.conn(), CeremonyKind::Register, Some(user), &state).await?;
    tx.commit().await?;
    Ok((token, challenge))
}

pub struct NewPasskey<'a> {
    pub ceremony: &'a Token,
    pub credential: &'a Value,
    pub name: &'a str,
}

fn verified(webauthn: &Webauthn, state: Value, credential: &Value) -> Result<Passkey, AppError> {
    let state: PasskeyRegistration = serde_json::from_value(state).map_err(internal)?;
    let credential: RegisterPublicKeyCredential =
        serde_json::from_value(credential.clone()).map_err(|_| passkey_invalid())?;
    webauthn
        .finish_passkey_registration(&credential, &state)
        .map_err(|_| passkey_invalid())
}

pub async fn finish_registration(
    db: &Db,
    settings: Option<&WebauthnSettings>,
    user: UserId,
    input: NewPasskey<'_>,
    ctx: &EventContext,
) -> Result<PasskeyView, AppError> {
    let webauthn = relying_party(settings)?;
    let name = valid_name(input.name)?;
    let mut tx = db.system_tx().await?;
    let taken = take(tx.conn(), input.ceremony, CeremonyKind::Register).await?;
    let Some((Some(owner), state)) = taken.filter(|(owner, _)| *owner == Some(user)) else {
        return Err(ceremony_invalid());
    };
    let passkey = match verified(&webauthn, state, input.credential) {
        Ok(passkey) => passkey,
        Err(error) => {
            tx.commit().await?;
            return Err(error);
        }
    };
    let credential_id = passkey.cred_id().as_ref().to_vec();
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM passkeys WHERE credential_id = $1)")
            .bind(&credential_id)
            .fetch_one(tx.conn())
            .await
            .map_err(DbError::from)?;
    let rejection = if exists {
        Some(conflict(
            PASSKEY_EXISTS,
            "This passkey is already registered",
        ))
    } else if count(tx.conn(), owner).await? >= MAX_PASSKEYS {
        Some(limit_reached())
    } else {
        None
    };
    if let Some(rejection) = rejection {
        tx.commit().await?;
        return Err(rejection);
    }
    let stored = serde_json::to_value(&passkey).map_err(internal)?;
    let view: PasskeyView = sqlx::query_as(&format!(
        "INSERT INTO passkeys (user_id, credential_id, passkey, name) \
         VALUES ($1, $2, $3, $4) RETURNING {}",
        columns()
    ))
    .bind(owner.as_uuid())
    .bind(&credential_id)
    .bind(&stored)
    .bind(&name)
    .fetch_one(tx.conn())
    .await
    .map_err(DbError::from)?;
    record_event(tx.conn(), EventKind::PasskeyRegistered, Some(owner), ctx).await?;
    tx.commit().await?;
    Ok(view)
}

pub async fn list_passkeys(db: &Db, user: UserId) -> Result<Vec<PasskeyView>, AppError> {
    let mut tx = db.system_tx().await?;
    let views = sqlx::query_as(&format!(
        "SELECT {} FROM passkeys WHERE user_id = $1 ORDER BY seq, id",
        columns()
    ))
    .bind(user.as_uuid())
    .fetch_all(tx.conn())
    .await
    .map_err(DbError::from)?;
    tx.commit().await?;
    Ok(views)
}

pub async fn rename_passkey(
    db: &Db,
    user: UserId,
    id: Uuid,
    name: &str,
    ctx: &EventContext,
) -> Result<PasskeyView, AppError> {
    let name = valid_name(name)?;
    let mut tx = db.system_tx().await?;
    let view: PasskeyView = sqlx::query_as(&format!(
        "UPDATE passkeys SET name = $3 WHERE id = $1 AND user_id = $2 RETURNING {}",
        columns()
    ))
    .bind(id)
    .bind(user.as_uuid())
    .bind(&name)
    .fetch_optional(tx.conn())
    .await
    .map_err(DbError::from)?
    .ok_or(AppError::NotFound)?;
    record_event(tx.conn(), EventKind::PasskeyRenamed, Some(user), ctx).await?;
    tx.commit().await?;
    Ok(view)
}

pub async fn remove_passkey(
    db: &Db,
    user: UserId,
    id: Uuid,
    ctx: &EventContext,
) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    let removed = sqlx::query("DELETE FROM passkeys WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(user.as_uuid())
        .execute(tx.conn())
        .await
        .map_err(DbError::from)?
        .rows_affected();
    if removed == 0 {
        return Err(AppError::NotFound);
    }
    record_event(tx.conn(), EventKind::PasskeyRemoved, Some(user), ctx).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_match_the_policy() {
        assert_eq!(MAX_PASSKEYS, 20);
        assert_eq!(MAX_PASSKEY_NAME_CHARS, 60);
    }

    #[test]
    fn names_are_trimmed_and_limited() {
        assert_eq!(valid_name("  Laptop ").unwrap(), "Laptop");
        assert_eq!(valid_name(&"é".repeat(60)).unwrap(), "é".repeat(60));
        assert_eq!(valid_name("a").unwrap(), "a");
        for bad in ["", "   ", &"a".repeat(61)] {
            let AppError::Validation { fields } = valid_name(bad).unwrap_err() else {
                unreachable!("expected a validation error");
            };
            assert_eq!(fields[0].field, "name");
            assert_eq!(fields[0].code, "invalid_length");
        }
    }

    #[test]
    fn errors_have_their_codes() {
        assert_eq!(unavailable().code(), "passkeys_unavailable");
        assert_eq!(unavailable().status_code(), 503);
        assert_eq!(ceremony_invalid().code(), "ceremony_invalid");
        assert_eq!(ceremony_invalid().status_code(), 400);
        let AppError::Validation { fields } = passkey_invalid() else {
            unreachable!("expected a validation error");
        };
        assert_eq!(
            (fields[0].field.as_str(), fields[0].code.as_str()),
            ("credential", "passkey_invalid")
        );
        assert_eq!(limit_reached().code(), "passkey_limit");
        assert_eq!(limit_reached().status_code(), 409);
    }

    #[test]
    fn the_relying_party_comes_from_the_settings() {
        assert_eq!(relying_party(None).map(|_| ()), Err(unavailable()));
        let settings = WebauthnSettings::parse(
            "https://app.example.com",
            Some("example.com"),
            "Ledger Lane",
        )
        .unwrap();
        let webauthn = relying_party(Some(&settings)).unwrap();
        let (mut challenge, _) = webauthn
            .start_passkey_registration(Uuid::new_v4(), "ann@example.com", "Ann", None)
            .unwrap();
        require_resident_key(&mut challenge);
        let options = serde_json::to_value(&challenge).unwrap();
        assert_eq!(options["publicKey"]["rp"]["id"], "example.com");
        assert_eq!(options["publicKey"]["rp"]["name"], "Ledger Lane");
        let selection = &options["publicKey"]["authenticatorSelection"];
        assert_eq!(selection["residentKey"], "required");
        assert_eq!(selection["requireResidentKey"], true);
        assert_eq!(selection["userVerification"], "required");
        assert_eq!(internal("boom"), AppError::Internal("passkey: boom".into()));
    }
}
