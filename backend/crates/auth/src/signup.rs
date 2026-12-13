use std::ops::RangeInclusive;

use db::{Db, DbError};
use kernel::Code;
use kernel::codes::{INVALID_EMAIL, INVALID_LENGTH};
use kernel::{AppError, FieldError, MembershipRole, TenantId, UserId};
use rand::Rng;
use rand::rngs::OsRng;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::account_mail::{MailSetup, queue_signup_existing};
use crate::codes::{EMAIL_TAKEN, SLUG_TAKEN};
use crate::events::{EventContext, EventKind, record_event};
use crate::limits::{
    DISPLAY_NAME_CHARS, MAX_DISPLAY_NAME_CHARS, MAX_ORGANIZATION_NAME_CHARS, MIN_NAME_CHARS,
    ORGANIZATION_NAME_CHARS,
};
use crate::password::hash_password;
use crate::screening::{PasswordContext, PasswordPolicy};
use crate::session::{NewSession, insert_session};
use crate::throttle::{LoginPath, reserve_in, take_slot};
use crate::verify_email::queue_verification;

pub use kernel::email::normalize_email;

pub const MIN_SLUG_CHARS: usize = 2;
pub const MAX_SLUG_CHARS: usize = 50;
pub const SLUG_SUFFIX_CHARS: usize = 6;
pub const SLUG_RETRIES: usize = 5;
const SLUG_ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";

#[derive(Debug, Clone)]
pub struct SignupInput {
    pub email: String,
    pub password: String,
    pub display_name: String,
    pub organization_name: String,
}

#[derive(Debug)]
pub struct SignupResult {
    pub user_id: UserId,
    pub organization_id: TenantId,
    pub session: NewSession,
}

#[derive(Debug)]
pub enum SignupOutcome {
    Pending,
    SignedIn(SignupResult),
}

impl SignupOutcome {
    pub fn signed_in(self) -> Option<SignupResult> {
        match self {
            SignupOutcome::SignedIn(result) => Some(result),
            SignupOutcome::Pending => None,
        }
    }
}

struct Valid {
    email: String,
    display_name: String,
    organization_name: String,
}

fn name(value: &str, chars: RangeInclusive<usize>) -> Option<String> {
    let value = value.trim();
    let length = value.chars().count();
    chars.contains(&length).then(|| value.to_string())
}

fn field(field: &str, code: Code, message: String) -> FieldError {
    FieldError {
        field: field.into(),
        code,
        detail: None,
        message,
    }
}

fn validate(input: &SignupInput, password: Option<FieldError>) -> Result<Valid, AppError> {
    let email = normalize_email(&input.email);
    let display_name = name(&input.display_name, DISPLAY_NAME_CHARS);
    let organization_name = name(&input.organization_name, ORGANIZATION_NAME_CHARS);
    let mut fields = Vec::new();
    if email.is_none() {
        fields.push(field(
            "email",
            INVALID_EMAIL,
            "Email address is invalid".into(),
        ));
    }
    fields.extend(password);
    if display_name.is_none() {
        fields.push(field(
            "display_name",
            INVALID_LENGTH,
            format!("Display name must be {MIN_NAME_CHARS} to {MAX_DISPLAY_NAME_CHARS} characters"),
        ));
    }
    if organization_name.is_none() {
        fields.push(field(
            "organization_name",
            INVALID_LENGTH,
            format!(
                "Organization name must be {MIN_NAME_CHARS} to {MAX_ORGANIZATION_NAME_CHARS} characters"
            ),
        ));
    }
    match (email, display_name, organization_name) {
        (Some(email), Some(display_name), Some(organization_name)) if fields.is_empty() => {
            Ok(Valid {
                email,
                display_name,
                organization_name,
            })
        }
        _ => Err(AppError::Validation { fields }),
    }
}

pub fn slugify(name: &str) -> String {
    let mut slug = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            slug.push(c);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let mut slug = slug.trim_matches('-').to_string();
    if slug.len() < MIN_SLUG_CHARS {
        slug.push_str("org");
    }
    slug.truncate(MAX_SLUG_CHARS);
    slug
}

pub fn slug_suffix() -> String {
    (0..SLUG_SUFFIX_CHARS)
        .map(|_| char::from(SLUG_ALPHABET[OsRng.gen_range(0..SLUG_ALPHABET.len())]))
        .collect()
}

async fn insert_organization(conn: &mut PgConnection, name: &str) -> Result<TenantId, AppError> {
    let base = slugify(name);
    let mut slug = base.clone();
    for _ in 0..=SLUG_RETRIES {
        let id: Option<Uuid> = sqlx::query_scalar(
            "INSERT INTO organizations (name, slug) VALUES ($1, $2) \
             ON CONFLICT (slug) DO NOTHING RETURNING id",
        )
        .bind(name)
        .bind(&slug)
        .fetch_optional(&mut *conn)
        .await
        .map_err(DbError::from)?;
        if let Some(id) = id {
            return Ok(TenantId::from_uuid(id));
        }
        slug = format!("{base}-{}", slug_suffix());
    }
    Err(AppError::Conflict {
        code: SLUG_TAKEN,
        message: "No free organization slug was found".into(),
    })
}

async fn create_account(
    conn: &mut PgConnection,
    valid: &Valid,
    password_hash: &str,
) -> Result<Option<(UserId, TenantId)>, AppError> {
    let user: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO users (email, display_name) VALUES ($1, $2) \
         ON CONFLICT (email) DO NOTHING RETURNING id",
    )
    .bind(&valid.email)
    .bind(&valid.display_name)
    .fetch_optional(&mut *conn)
    .await
    .map_err(DbError::from)?;
    let Some(user) = user else {
        return Ok(None);
    };
    sqlx::query("INSERT INTO user_credentials (user_id, password_hash) VALUES ($1, $2)")
        .bind(user)
        .bind(password_hash)
        .execute(&mut *conn)
        .await
        .map_err(DbError::from)?;
    let organization_id = insert_organization(&mut *conn, &valid.organization_name).await?;
    sqlx::query("INSERT INTO memberships (organization_id, user_id, role) VALUES ($1, $2, $3)")
        .bind(organization_id.as_uuid())
        .bind(user)
        .bind(MembershipRole::Owner.as_str())
        .execute(&mut *conn)
        .await
        .map_err(DbError::from)?;
    Ok(Some((UserId::from_uuid(user), organization_id)))
}

async fn existing_user(conn: &mut PgConnection, email: &str) -> Result<Option<UserId>, AppError> {
    let user: Option<Uuid> = sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
        .bind(email)
        .fetch_optional(conn)
        .await
        .map_err(DbError::from)?;
    Ok(user.map(UserId::from_uuid))
}

async fn notify_existing(
    conn: &mut PgConnection,
    setup: MailSetup<'_>,
    user: UserId,
    email: &str,
) -> Result<(), AppError> {
    let path = LoginPath::SignupExisting(email);
    if reserve_in(&mut *conn, path).await?.is_none() {
        return Ok(());
    }
    queue_signup_existing(conn, setup, user).await?;
    Ok(())
}

async fn signed_in(
    db: &Db,
    valid: &Valid,
    password_hash: &str,
    context: &EventContext,
) -> Result<SignupResult, AppError> {
    let mut tx = db.system_tx().await?;
    let Some((user_id, organization_id)) = create_account(tx.conn(), valid, password_hash).await?
    else {
        return Err(AppError::Conflict {
            code: EMAIL_TAKEN,
            message: "Email address is already registered".into(),
        });
    };
    let active = Some(organization_id);
    let session = insert_session(tx.conn(), user_id, active, context, None).await?;
    tx.commit().await?;
    Ok(SignupResult {
        user_id,
        organization_id,
        session,
    })
}

async fn pending(
    db: &Db,
    setup: MailSetup<'_>,
    valid: &Valid,
    password_hash: &str,
    context: &EventContext,
) -> Result<(), AppError> {
    let mut tx = db.system_tx().await?;
    let user = match create_account(tx.conn(), valid, password_hash).await? {
        Some((user, _)) => {
            queue_verification(tx.conn(), setup, user).await?;
            Some(user)
        }
        None => {
            let user = existing_user(tx.conn(), &valid.email).await?;
            if let Some(user) = user {
                notify_existing(tx.conn(), setup, user, &valid.email).await?;
            }
            user
        }
    };
    record_event(tx.conn(), EventKind::SignupRequested, user, context).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn signup(
    db: &Db,
    policy: &PasswordPolicy,
    mail: Option<MailSetup<'_>>,
    input: SignupInput,
    context: &EventContext,
) -> Result<SignupOutcome, AppError> {
    let password_context = PasswordContext {
        email: input.email.clone(),
        display_name: input.display_name.clone(),
        organization_names: vec![input.organization_name.clone()],
    };
    let password = policy.screen(&input.password, &password_context).await?;
    let valid = validate(&input, password)?;
    take_slot(db, LoginPath::Signup(context.ip)).await?;
    let password_hash = hash_password(input.password).await?;
    match mail {
        Some(setup) => {
            pending(db, setup, &valid, &password_hash, context).await?;
            Ok(SignupOutcome::Pending)
        }
        None => signed_in(db, &valid, &password_hash, context)
            .await
            .map(SignupOutcome::SignedIn),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::password::password_error;

    fn input(email: &str, password: &str, display: &str, org: &str) -> SignupInput {
        SignupInput {
            email: email.into(),
            password: password.into(),
            display_name: display.into(),
            organization_name: org.into(),
        }
    }

    fn failing(input: &SignupInput) -> Vec<(String, &'static str)> {
        match validate(input, password_error(&input.password)) {
            Err(AppError::Validation { fields }) => fields
                .into_iter()
                .map(|f| (f.field, f.code.as_str()))
                .collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn emails_are_trimmed_lowercased_and_checked() {
        assert_eq!(
            normalize_email(" Ann@Example.COM "),
            Some("ann@example.com".into())
        );
        for bad in ["", "ann", "@example.com", "ann@", "a@b@c", "  @  "] {
            assert_eq!(normalize_email(bad), None, "{bad}");
        }
        let local = "a".repeat(64);
        let longest = format!("{local}@{}", "b".repeat(254 - 65));
        assert_eq!(longest.len(), 254);
        assert_eq!(normalize_email(&longest), Some(longest.clone()));
        assert_eq!(normalize_email(&format!("{longest}c")), None);
        let wide = format!("é@{}", "é".repeat(252));
        assert_eq!(normalize_email(&wide), Some(wide.clone()));
    }

    #[test]
    fn valid_input_is_normalized() {
        let valid = validate(&input(" A@B.nl ", "twelve chars", " Ann ", " Acme "), None).unwrap();
        assert_eq!(valid.email, "a@b.nl");
        assert_eq!(valid.display_name, "Ann");
        assert_eq!(valid.organization_name, "Acme");
        let long = "n".repeat(120);
        let valid = validate(&input("a@b.nl", "twelve chars", &long, "é"), None).unwrap();
        assert_eq!(valid.display_name, long);
    }

    #[test]
    fn every_failing_field_is_listed() {
        let all = input("nope", "short", "  ", &"x".repeat(121));
        assert_eq!(
            failing(&all),
            vec![
                ("email".to_string(), "invalid_email"),
                ("password".to_string(), "password_length"),
                ("display_name".to_string(), "invalid_length"),
                ("organization_name".to_string(), "invalid_length"),
            ]
        );
        let one = input("a@b.nl", "twelve chars", "Ann", "");
        assert_eq!(
            failing(&one),
            vec![("organization_name".to_string(), "invalid_length")]
        );
        let display = input("a@b.nl", "twelve chars", "", "Acme");
        assert_eq!(
            failing(&display),
            vec![("display_name".to_string(), "invalid_length")]
        );
        let password = input("a@b.nl", "eleven char", "Ann", "Acme");
        assert_eq!(
            failing(&password),
            vec![("password".to_string(), "password_length")]
        );
        let email = input("a@", "twelve chars", "Ann", "Acme");
        assert_eq!(
            failing(&email),
            vec![("email".to_string(), "invalid_email")]
        );
    }

    #[test]
    fn slugs_follow_the_rules() {
        assert_eq!(slugify("Acme"), "acme");
        assert_eq!(slugify("  Acme & Sons, B.V.  "), "acme-sons-b-v");
        assert_eq!(slugify("--Hello__World--"), "hello-world");
        assert_eq!(slugify("Café 42"), "caf-42");
        assert_eq!(slugify("!!!"), "org");
        assert_eq!(slugify("A"), "aorg");
        assert_eq!(slugify("ab"), "ab");
        assert_eq!(slugify(&"x".repeat(80)), "x".repeat(50));
        assert_eq!(
            slugify(&format!("{} z", "y".repeat(49))),
            format!("{}-", "y".repeat(49))
        );
    }

    #[test]
    fn suffixes_are_six_lowercase_alphanumerics() {
        let first = slug_suffix();
        assert_eq!(first.len(), 6);
        assert!(
            first
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        );
        assert_ne!(first, slug_suffix());
        let joined: String = (0..200).map(|_| slug_suffix()).collect();
        assert!(joined.contains('9'));
        assert!(joined.contains('a'));
        assert!(joined.contains('z'));
    }
}
