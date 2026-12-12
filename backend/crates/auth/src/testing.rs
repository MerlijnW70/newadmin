use std::collections::HashMap;

use serde::Serialize;
use serde_json::Value;
use webauthn_authenticator_rs::AuthenticatorBackend;
use webauthn_authenticator_rs::softpasskey::SoftPasskey;
use webauthn_rs::prelude::{CreationChallengeResponse, RequestChallengeResponse, Url};
use webauthn_rs_proto::AllowCredentials;

pub const TEST_ORIGIN: &str = "https://app.example.com";

const TIMEOUT_MS: u32 = 60_000;

pub struct TestPasskey {
    authenticator: SoftPasskey,
    origin: Url,
    handles: HashMap<Vec<u8>, Vec<u8>>,
}

fn failed(error: impl std::fmt::Debug) -> String {
    format!("{error:?}")
}

fn convert<T: serde::de::DeserializeOwned>(value: &impl Serialize) -> Result<T, String> {
    serde_json::to_value(value)
        .and_then(serde_json::from_value)
        .map_err(failed)
}

impl TestPasskey {
    pub fn new() -> Result<Self, String> {
        Self::at(TEST_ORIGIN)
    }

    pub fn at(origin: &str) -> Result<Self, String> {
        Ok(TestPasskey {
            authenticator: SoftPasskey::new(true),
            origin: Url::parse(origin).map_err(failed)?,
            handles: HashMap::new(),
        })
    }

    pub fn use_origin(&mut self, origin: &str) -> Result<(), String> {
        self.origin = Url::parse(origin).map_err(failed)?;
        Ok(())
    }

    pub fn register(&mut self, options: &impl Serialize) -> Result<Value, String> {
        let options: CreationChallengeResponse = convert(options)?;
        let mut options = options.public_key;
        let handle = options.user.id.as_ref().to_vec();
        if let Some(selection) = options.authenticator_selection.as_mut() {
            selection.require_resident_key = false;
            selection.resident_key = None;
        }
        let credential = self
            .authenticator
            .perform_register(self.origin.clone(), options, TIMEOUT_MS)
            .map_err(failed)?;
        self.handles
            .insert(credential.raw_id.as_ref().to_vec(), handle);
        serde_json::to_value(&credential).map_err(failed)
    }

    pub fn sign(&mut self, options: &impl Serialize) -> Result<Value, String> {
        self.assert(options, false)
    }

    pub fn sign_own(&mut self, options: &impl Serialize) -> Result<Value, String> {
        self.assert(options, true)
    }

    fn assert(&mut self, options: &impl Serialize, own: bool) -> Result<Value, String> {
        let options: RequestChallengeResponse = convert(options)?;
        let mut options = options.public_key;
        if own || options.allow_credentials.is_empty() {
            options.allow_credentials = self
                .handles
                .keys()
                .map(|id| AllowCredentials {
                    type_: "public-key".into(),
                    id: id.clone().into(),
                    transports: None,
                })
                .collect();
        }
        let mut credential = self
            .authenticator
            .perform_auth(self.origin.clone(), options, TIMEOUT_MS)
            .map_err(failed)?;
        credential.response.user_handle = self
            .handles
            .get(credential.raw_id.as_ref())
            .cloned()
            .map(Into::into);
        serde_json::to_value(&credential).map_err(failed)
    }
}

pub async fn mark_verified(db: &db::Db, user: kernel::UserId) -> Result<(), String> {
    sqlx::query(
        "UPDATE users SET email_verified_at = coalesce(email_verified_at, now()) WHERE id = $1",
    )
    .bind(user.as_uuid())
    .execute(db.pool())
    .await
    .map_err(failed)?;
    Ok(())
}
