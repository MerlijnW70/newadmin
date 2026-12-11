use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use config::DataKey;
use kernel::{AppError, UserId};
use rand::RngCore;
use rand::rngs::OsRng;

pub const NONCE_BYTES: usize = 12;

fn cipher(key: &DataKey) -> Aes256Gcm {
    Aes256Gcm::new(&(*key.expose()).into())
}

pub fn seal(key: &DataKey, user_id: UserId, plaintext: &[u8]) -> Result<Vec<u8>, AppError> {
    let mut nonce = [0u8; NONCE_BYTES];
    OsRng.fill_bytes(&mut nonce);
    let aad = user_id.as_uuid();
    let payload = Payload {
        msg: plaintext,
        aad: aad.as_bytes(),
    };
    let sealed = cipher(key)
        .encrypt(&Nonce::from(nonce), payload)
        .map_err(|_| AppError::Internal("sealing failed".into()))?;
    Ok([nonce.as_slice(), sealed.as_slice()].concat())
}

pub fn open(key: &DataKey, user_id: UserId, sealed: &[u8]) -> Result<Vec<u8>, AppError> {
    let failed = || AppError::Internal("sealed value cannot be opened".into());
    let (nonce, body) = sealed
        .split_first_chunk::<NONCE_BYTES>()
        .ok_or_else(failed)?;
    let aad = user_id.as_uuid();
    let payload = Payload {
        msg: body,
        aad: aad.as_bytes(),
    };
    cipher(key)
        .decrypt(&Nonce::from(*nonce), payload)
        .map_err(|_| failed())
}
