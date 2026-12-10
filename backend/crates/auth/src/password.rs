use argon2::password_hash::SaltString;
use argon2::{Algorithm, Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier, Version};
use kernel::{AppError, FieldError};
use rand::rngs::OsRng;

pub const MIN_PASSWORD_CHARS: usize = 12;
pub const MAX_PASSWORD_CHARS: usize = 128;
pub const MEMORY_KIB: u32 = 19456;
pub const ITERATIONS: u32 = 2;
pub const PARALLELISM: u32 = 1;
pub const DUMMY_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$BHPQkiFdsrTfknlNOrT3vQ$Jqwm76AEura3xcvR9FPO0caLUZVqbTOgIczwds5p2dc";

pub fn password_error(password: &str) -> Option<FieldError> {
    let length = password.chars().count();
    if (MIN_PASSWORD_CHARS..=MAX_PASSWORD_CHARS).contains(&length) {
        return None;
    }
    Some(FieldError {
        field: "password".into(),
        code: "password_length",
        message: format!(
            "Password must be {MIN_PASSWORD_CHARS} to {MAX_PASSWORD_CHARS} characters"
        ),
    })
}

pub fn validate_password(password: &str) -> Result<(), AppError> {
    match password_error(password) {
        Some(error) => Err(AppError::Validation {
            fields: vec![error],
        }),
        None => Ok(()),
    }
}

fn hasher() -> Result<Argon2<'static>, AppError> {
    let params = Params::new(MEMORY_KIB, ITERATIONS, PARALLELISM, None)
        .map_err(|error| AppError::Internal(format!("argon2 params: {error}")))?;
    Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
}

fn hash_blocking(password: &str) -> Result<String, AppError> {
    let salt = SaltString::generate(&mut OsRng);
    let hash = hasher()?
        .hash_password(password.as_bytes(), &salt)
        .map_err(|error| AppError::Internal(format!("argon2 hash: {error}")))?;
    Ok(hash.to_string())
}

fn verify_blocking(password: &str, stored: &str) -> Result<bool, AppError> {
    let parsed = PasswordHash::new(stored)
        .map_err(|error| AppError::Internal(format!("stored hash: {error}")))?;
    Ok(hasher()?
        .verify_password(password.as_bytes(), &parsed)
        .is_ok())
}

async fn blocking<T, F>(work: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, AppError> + Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| AppError::Internal(format!("blocking task: {error}")))?
}

pub async fn hash_password(password: String) -> Result<String, AppError> {
    blocking(move || hash_blocking(&password)).await
}

pub async fn verify_password(password: String, stored: String) -> Result<bool, AppError> {
    blocking(move || verify_blocking(&password, &stored)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_are_counted_in_chars() {
        assert_eq!(validate_password(&"a".repeat(12)), Ok(()));
        assert_eq!(validate_password(&"a".repeat(128)), Ok(()));
        assert_eq!(validate_password(&"é".repeat(12)), Ok(()));
        assert_eq!(validate_password(&"€".repeat(128)), Ok(()));
    }

    #[test]
    fn short_and_long_passwords_are_rejected() {
        for password in [String::new(), "a".repeat(11), "a".repeat(129)] {
            assert_eq!(
                validate_password(&password),
                Err(AppError::Validation {
                    fields: vec![FieldError {
                        field: "password".into(),
                        code: "password_length",
                        message: "Password must be 12 to 128 characters".into(),
                    }],
                })
            );
        }
    }

    #[test]
    fn dummy_hash_is_a_valid_argon2id_hash_with_the_parameters() {
        assert!(DUMMY_HASH.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
        assert!(PasswordHash::new(DUMMY_HASH).is_ok());
    }

    #[tokio::test]
    async fn dummy_hash_verifies_as_a_mismatch() {
        let result = verify_password("correct horse battery".into(), DUMMY_HASH.into()).await;
        assert_eq!(result, Ok(false));
    }

    #[tokio::test]
    async fn hashes_are_salted_and_verify() {
        let first = hash_password("correct horse battery".into()).await.unwrap();
        let second = hash_password("correct horse battery".into()).await.unwrap();
        assert_ne!(first, second);
        assert!(first.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
        let ok = verify_password("correct horse battery".into(), first.clone()).await;
        assert_eq!(ok, Ok(true));
        let bad = verify_password("correct horse batterz".into(), first).await;
        assert_eq!(bad, Ok(false));
    }

    #[tokio::test]
    async fn unparseable_hashes_are_internal_errors() {
        let result = verify_password("whatever password".into(), "not-a-hash".into()).await;
        let detail = PasswordHash::new("not-a-hash").unwrap_err();
        assert_eq!(
            result,
            Err(AppError::Internal(format!("stored hash: {detail}")))
        );
    }
}
