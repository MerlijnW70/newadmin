use std::net::IpAddr;

use config::WebauthnSettings;
use db::{Db, DbError};
use kernel::{AppError, UserId};
use serde_json::Value;
use sqlx::PgConnection;
use webauthn_rs::Webauthn;
use webauthn_rs::prelude::{
    AuthenticationResult, DiscoverableAuthentication, DiscoverableKey, Passkey,
    PasskeyAuthentication, PublicKeyCredential, RequestChallengeResponse,
};

use crate::account_mail::{MailSetup, queue_login_alert};
use crate::ceremony::{CeremonyKind, store, take};
use crate::device::{issue_device, owns_device};
use crate::events::{EventContext, EventKind, record_event};
use crate::login::{LoginResult, oldest_organization};
use crate::passkey::{ceremony_invalid, internal, relying_party, stored_passkeys};
use crate::session::{insert_session, mark_authenticated};
use crate::throttle::{LoginPath, blocked_in, release_in, reserve_in};
use crate::token::Token;
use crate::verify_email::require_verified;

#[derive(Debug)]
pub struct PasskeyContext<'a> {
    pub ip: IpAddr,
    pub user_agent: Option<&'a str>,
    pub device: Option<&'a Token>,
}

struct Stored {
    passkey: Passkey,
    active: bool,
}

async fn stored(
    conn: &mut PgConnection,
    credential_id: &[u8],
    user: UserId,
) -> Result<Option<Stored>, AppError> {
    let row: Option<(Value, bool)> = sqlx::query_as(
        "SELECT p.passkey, u.disabled_at IS NULL \
         FROM passkeys p JOIN users u ON u.id = p.user_id \
         WHERE p.credential_id = $1 AND p.user_id = $2",
    )
    .bind(credential_id)
    .bind(user.as_uuid())
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    let Some((passkey, active)) = row else {
        return Ok(None);
    };
    Ok(Some(Stored {
        passkey: serde_json::from_value(passkey).map_err(internal)?,
        active,
    }))
}

async fn save_use(
    conn: &mut PgConnection,
    mut passkey: Passkey,
    result: &AuthenticationResult,
) -> Result<(), AppError> {
    passkey.update_credential(result);
    let encoded = serde_json::to_value(&passkey).map_err(internal)?;
    sqlx::query("UPDATE passkeys SET passkey = $2, last_used_at = now() WHERE credential_id = $1")
        .bind(passkey.cred_id().as_ref())
        .bind(&encoded)
        .execute(conn)
        .await
        .map_err(DbError::from)?;
    Ok(())
}

pub async fn start_login(
    db: &Db,
    settings: Option<&WebauthnSettings>,
    ip: IpAddr,
) -> Result<(Token, RequestChallengeResponse), AppError> {
    let webauthn = relying_party(settings)?;
    let mut tx = db.system_tx().await?;
    if blocked_in(tx.conn(), LoginPath::Passkey(ip)).await? {
        return Err(AppError::RateLimited);
    }
    let (challenge, state) = webauthn
        .start_discoverable_authentication()
        .map_err(internal)?;
    let state = serde_json::to_value(&state).map_err(internal)?;
    let token = store(tx.conn(), CeremonyKind::Authenticate, None, &state).await?;
    tx.commit().await?;
    Ok((token, challenge))
}

async fn verify_login(
    conn: &mut PgConnection,
    webauthn: &Webauthn,
    state: Value,
    credential: &Value,
) -> Result<Result<UserId, Option<UserId>>, AppError> {
    let state: DiscoverableAuthentication = serde_json::from_value(state).map_err(internal)?;
    let Ok(response) = serde_json::from_value::<PublicKeyCredential>(credential.clone()) else {
        return Ok(Err(None));
    };
    let Ok((user, id)) = webauthn.identify_discoverable_authentication(&response) else {
        return Ok(Err(None));
    };
    let user = UserId::from_uuid(user);
    let Some(stored) = stored(&mut *conn, id, user).await? else {
        return Ok(Err(None));
    };
    if !stored.active {
        return Ok(Err(Some(user)));
    }
    let key = DiscoverableKey::from(&stored.passkey);
    let Ok(result) = webauthn.finish_discoverable_authentication(&response, state, &[key]) else {
        return Ok(Err(Some(user)));
    };
    save_use(conn, stored.passkey, &result).await?;
    Ok(Ok(user))
}

async fn signed_in(
    conn: &mut PgConnection,
    user: UserId,
    mail: Option<MailSetup<'_>>,
    input: &PasskeyContext<'_>,
) -> Result<LoginResult, AppError> {
    let trusted = match input.device {
        Some(token) if owns_device(&mut *conn, token, user).await? => Some(token.hash()),
        _ => None,
    };
    let context = EventContext::new(input.ip, input.user_agent, trusted.is_some());
    let (device, device_hash) = match trusted {
        Some(hash) => (None, hash),
        None => {
            let token = issue_device(&mut *conn, user).await?;
            record_event(&mut *conn, EventKind::DeviceTrusted, Some(user), &context).await?;
            if let Some(setup) = mail {
                queue_login_alert(&mut *conn, setup.key, user, &context).await?;
            }
            let hash = token.hash();
            (Some(token), hash)
        }
    };
    let active_organization_id = oldest_organization(&mut *conn, user).await?;
    let active = active_organization_id;
    let session = insert_session(&mut *conn, user, active, &context, Some(device_hash)).await?;
    for kind in [EventKind::PasskeyLoginSucceeded, EventKind::LoginSucceeded] {
        record_event(&mut *conn, kind, Some(user), &context).await?;
    }
    Ok(LoginResult {
        user_id: user,
        active_organization_id,
        session,
        device,
    })
}

pub async fn finish_login(
    db: &Db,
    settings: Option<&WebauthnSettings>,
    mail: Option<MailSetup<'_>>,
    ceremony: &Token,
    credential: &Value,
    input: &PasskeyContext<'_>,
) -> Result<LoginResult, AppError> {
    let webauthn = relying_party(settings)?;
    let mut tx = db.system_tx().await?;
    let Some((_, state)) = take(tx.conn(), ceremony, CeremonyKind::Authenticate).await? else {
        return Err(ceremony_invalid());
    };
    let path = LoginPath::Passkey(input.ip);
    let Some(reservation) = reserve_in(tx.conn(), path).await? else {
        return Err(AppError::RateLimited);
    };
    match verify_login(tx.conn(), &webauthn, state, credential).await? {
        Ok(user) => {
            release_in(tx.conn(), &reservation).await?;
            let context = EventContext::new(input.ip, input.user_agent, false);
            if let Err(error) = require_verified(tx.conn(), user, mail, &context).await {
                tx.commit().await?;
                return Err(error);
            }
            let result = signed_in(tx.conn(), user, mail, input).await?;
            tx.commit().await?;
            Ok(result)
        }
        Err(user) => {
            let context = EventContext::new(input.ip, input.user_agent, false);
            record_event(tx.conn(), EventKind::PasskeyLoginFailed, user, &context).await?;
            tx.commit().await?;
            Err(AppError::Unauthorized)
        }
    }
}

pub async fn start_reauth(
    db: &Db,
    settings: Option<&WebauthnSettings>,
    user: UserId,
) -> Result<(Token, RequestChallengeResponse), AppError> {
    let webauthn = relying_party(settings)?;
    let mut tx = db.system_tx().await?;
    if blocked_in(tx.conn(), LoginPath::Reauth(user)).await? {
        return Err(AppError::RateLimited);
    }
    let passkeys = stored_passkeys(tx.conn(), user).await?;
    if passkeys.is_empty() {
        return Err(AppError::NotFound);
    }
    let (challenge, state) = webauthn
        .start_passkey_authentication(&passkeys)
        .map_err(internal)?;
    let state = serde_json::to_value(&state).map_err(internal)?;
    let token = store(tx.conn(), CeremonyKind::Reauth, Some(user), &state).await?;
    tx.commit().await?;
    Ok((token, challenge))
}

async fn verify_reauth(
    conn: &mut PgConnection,
    webauthn: &Webauthn,
    user: UserId,
    state: Value,
    credential: &Value,
) -> Result<(), AppError> {
    let state: PasskeyAuthentication = serde_json::from_value(state).map_err(internal)?;
    let response = serde_json::from_value::<PublicKeyCredential>(credential.clone())
        .map_err(|_| AppError::Unauthorized)?;
    let stored = stored(&mut *conn, response.raw_id.as_ref(), user)
        .await?
        .filter(|stored| stored.active)
        .ok_or(AppError::Unauthorized)?;
    let result = webauthn
        .finish_passkey_authentication(&response, &state)
        .map_err(|_| AppError::Unauthorized)?;
    save_use(conn, stored.passkey, &result).await
}

pub struct PasskeyReauth<'a> {
    pub session: &'a Token,
    pub ceremony: &'a Token,
    pub credential: &'a Value,
}

pub async fn finish_reauth(
    db: &Db,
    settings: Option<&WebauthnSettings>,
    user: UserId,
    input: PasskeyReauth<'_>,
    ctx: &EventContext,
) -> Result<(), AppError> {
    let webauthn = relying_party(settings)?;
    let mut tx = db.system_tx().await?;
    let taken = take(tx.conn(), input.ceremony, CeremonyKind::Reauth).await?;
    let Some((_, state)) = taken.filter(|(owner, _)| *owner == Some(user)) else {
        return Err(ceremony_invalid());
    };
    let Some(reservation) = reserve_in(tx.conn(), LoginPath::Reauth(user)).await? else {
        return Err(AppError::RateLimited);
    };
    let verified = verify_reauth(tx.conn(), &webauthn, user, state, input.credential).await;
    if let Err(error) = verified {
        if error != AppError::Unauthorized {
            return Err(error);
        }
        record_event(tx.conn(), EventKind::ReauthFailed, Some(user), ctx).await?;
        tx.commit().await?;
        return Err(error);
    }
    release_in(tx.conn(), &reservation).await?;
    mark_authenticated(tx.conn(), user, input.session).await?;
    record_event(tx.conn(), EventKind::Reauthenticated, Some(user), ctx).await?;
    tx.commit().await?;
    Ok(())
}
