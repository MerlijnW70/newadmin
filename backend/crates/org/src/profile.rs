use commands::{Command, CommandCtx};
use db::{Db, DbError};
use kernel::Code;
use kernel::codes::{
    INVALID_COC_NUMBER, INVALID_COUNTRY, INVALID_EMAIL, INVALID_LENGTH, INVALID_PHONE,
    INVALID_POSTAL_CODE, INVALID_VAT_NUMBER, STALE_VERSION,
};
use kernel::contact::{
    DEFAULT_COUNTRY, VAT_SEPARATORS, normalize_coc_number, normalize_country, normalize_phone,
    normalize_postal_code, normalize_vat_number,
};
use kernel::email::normalize_email;
use kernel::iban::normalize_iban;
use kernel::{AppError, AppResult, FieldError, Permission, TenantId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use utoipa::ToSchema;

use crate::codes::{INVALID_BIC, INVALID_IBAN, INVALID_URL};

pub const MAX_LEGAL_NAME_CHARS: usize = 200;
pub const MAX_STREET_CHARS: usize = 200;
pub const MAX_CITY_CHARS: usize = 100;
pub const MAX_WEBSITE_CHARS: usize = 200;
pub const WEBSITE_SCHEMES: [&str; 2] = ["https://", "http://"];
pub const INVOICING_FIELDS: [&str; 7] = [
    "legal_name",
    "address.street",
    "address.postal_code",
    "address.city",
    "vat_number",
    "coc_number",
    "iban",
];

type Spec = (&'static str, Code, &'static str);

const LEGAL_NAME: Spec = (
    "legal_name",
    INVALID_LENGTH,
    "Legal name must be 1 to 200 characters",
);
const STREET: Spec = ("address.street", INVALID_LENGTH, "Street is too long");
const POSTAL: Spec = (
    "address.postal_code",
    INVALID_POSTAL_CODE,
    "Postal code is invalid",
);
const CITY: Spec = ("address.city", INVALID_LENGTH, "City is too long");
const COUNTRY: Spec = (
    "address.country_code",
    INVALID_COUNTRY,
    "Country is invalid",
);
const VAT: Spec = ("vat_number", INVALID_VAT_NUMBER, "VAT number is invalid");
const COC: Spec = ("coc_number", INVALID_COC_NUMBER, "KvK number is invalid");
const IBAN: Spec = ("iban", INVALID_IBAN, "IBAN is invalid");
const BIC: Spec = ("bic", INVALID_BIC, "BIC is invalid");
const EMAIL: Spec = ("email", INVALID_EMAIL, "Email address is invalid");
const PHONE: Spec = ("phone", INVALID_PHONE, "Phone number is invalid");
const WEBSITE: Spec = (
    "website",
    INVALID_URL,
    "Website must be an http or https address",
);

const PROFILE_COLUMNS: &str = "legal_name, street, postal_code, city, country_code, vat_number, \
     coc_number, iban, bic, email::text AS email, phone, website, profile_version";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ProfileAddressInput {
    pub street: Option<String>,
    pub postal_code: Option<String>,
    pub city: Option<String>,
    pub country_code: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ProfileInput {
    pub legal_name: Option<String>,
    #[serde(default)]
    pub address: ProfileAddressInput,
    pub vat_number: Option<String>,
    pub coc_number: Option<String>,
    pub iban: Option<String>,
    pub bic: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub website: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ToSchema)]
pub struct ProfileAddress {
    pub street: Option<String>,
    pub postal_code: Option<String>,
    pub city: Option<String>,
    pub country_code: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ValidProfile {
    pub legal_name: Option<String>,
    pub address: ProfileAddress,
    pub vat_number: Option<String>,
    pub coc_number: Option<String>,
    pub iban: Option<String>,
    pub bic: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub website: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct OrganizationProfile {
    pub legal_name: Option<String>,
    pub address: ProfileAddress,
    pub vat_number: Option<String>,
    pub coc_number: Option<String>,
    pub iban: Option<String>,
    pub bic: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub website: Option<String>,
    pub version: i32,
    pub missing_for_invoicing: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateProfile {
    pub expected_version: i32,
    pub profile: ProfileInput,
}

#[derive(Debug, sqlx::FromRow)]
struct ProfileRow {
    legal_name: Option<String>,
    street: Option<String>,
    postal_code: Option<String>,
    city: Option<String>,
    country_code: String,
    vat_number: Option<String>,
    coc_number: Option<String>,
    iban: Option<String>,
    bic: Option<String>,
    email: Option<String>,
    phone: Option<String>,
    website: Option<String>,
    profile_version: i32,
}

pub fn missing_for_invoicing(profile: &ValidProfile) -> Vec<String> {
    let address = &profile.address;
    let values = [
        &profile.legal_name,
        &address.street,
        &address.postal_code,
        &address.city,
        &profile.vat_number,
        &profile.coc_number,
        &profile.iban,
    ];
    INVOICING_FIELDS
        .iter()
        .zip(values)
        .filter(|(_, value)| value.is_none())
        .map(|(field, _)| field.to_string())
        .collect()
}

pub fn missing_for_quotes(profile: &ValidProfile) -> Vec<String> {
    let mut missing = missing_for_invoicing(profile);
    missing.retain(|field| field != "iban");
    missing
}

impl OrganizationProfile {
    pub fn new(profile: ValidProfile, version: i32) -> OrganizationProfile {
        let missing_for_invoicing = missing_for_invoicing(&profile);
        OrganizationProfile {
            legal_name: profile.legal_name,
            address: profile.address,
            vat_number: profile.vat_number,
            coc_number: profile.coc_number,
            iban: profile.iban,
            bic: profile.bic,
            email: profile.email,
            phone: profile.phone,
            website: profile.website,
            version,
            missing_for_invoicing,
        }
    }
}

impl From<ProfileRow> for OrganizationProfile {
    fn from(row: ProfileRow) -> OrganizationProfile {
        let version = row.profile_version;
        OrganizationProfile::new(row.into(), version)
    }
}

impl From<ProfileRow> for ValidProfile {
    fn from(row: ProfileRow) -> ValidProfile {
        ValidProfile {
            legal_name: row.legal_name,
            address: ProfileAddress {
                street: row.street,
                postal_code: row.postal_code,
                city: row.city,
                country_code: row.country_code,
            },
            vat_number: row.vat_number,
            coc_number: row.coc_number,
            iban: row.iban,
            bic: row.bic,
            email: row.email,
            phone: row.phone,
            website: row.website,
        }
    }
}

struct Errors(Vec<FieldError>);

impl Errors {
    fn take<T: Default>(&mut self, (field, code, message): Spec, value: Option<T>) -> T {
        value.unwrap_or_else(|| {
            self.0.push(FieldError {
                field: field.into(),
                code,
                detail: None,
                message: message.into(),
            });
            T::default()
        })
    }
}

fn optional(
    value: Option<&str>,
    clean: impl Fn(&str) -> String,
    check: impl Fn(&str) -> Option<String>,
) -> Option<Option<String>> {
    match value.map(clean).filter(|value| !value.is_empty()) {
        None => Some(None),
        Some(value) => check(&value).map(Some),
    }
}

fn trimmed(value: &str) -> String {
    value.trim().to_string()
}

fn without_separators(value: &str) -> String {
    value.trim_matches(VAT_SEPARATORS).to_string()
}

fn text(value: Option<&str>, max: usize) -> Option<Option<String>> {
    optional(value, trimmed, |value| {
        (value.chars().count() <= max).then(|| value.to_string())
    })
}

fn bic(value: &str) -> Option<String> {
    let value: String = value.chars().filter(|c| *c != ' ').collect();
    let value = value.to_uppercase();
    let chars: Vec<char> = value.chars().collect();
    let valid = [8, 11].contains(&chars.len())
        && chars
            .iter()
            .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase());
    valid.then_some(value)
}

fn website(value: &str) -> Option<String> {
    let scheme = WEBSITE_SCHEMES.iter().any(|s| value.starts_with(s));
    (scheme && value.chars().count() <= MAX_WEBSITE_CHARS).then(|| value.to_string())
}

pub fn validate(input: &ProfileInput) -> AppResult<ValidProfile> {
    let mut errors = Errors(Vec::new());
    let address = &input.address;
    let country_code = normalize_country(address.country_code.as_deref());
    let dutch = country_code.as_deref() == Some(DEFAULT_COUNTRY);
    let postal_code = optional(address.postal_code.as_deref(), trimmed, |v| {
        normalize_postal_code(v, dutch)
    });
    let coc_number = optional(input.coc_number.as_deref(), trimmed, |v| {
        normalize_coc_number(v, dutch)
    });
    let valid = ValidProfile {
        legal_name: errors.take(
            LEGAL_NAME,
            text(input.legal_name.as_deref(), MAX_LEGAL_NAME_CHARS),
        ),
        address: ProfileAddress {
            street: errors.take(STREET, text(address.street.as_deref(), MAX_STREET_CHARS)),
            postal_code: errors.take(POSTAL, postal_code),
            city: errors.take(CITY, text(address.city.as_deref(), MAX_CITY_CHARS)),
            country_code: errors.take(COUNTRY, country_code),
        },
        vat_number: errors.take(
            VAT,
            optional(
                input.vat_number.as_deref(),
                without_separators,
                normalize_vat_number,
            ),
        ),
        coc_number: errors.take(COC, coc_number),
        iban: errors.take(
            IBAN,
            optional(input.iban.as_deref(), trimmed, normalize_iban),
        ),
        bic: errors.take(BIC, optional(input.bic.as_deref(), trimmed, bic)),
        email: errors.take(
            EMAIL,
            optional(input.email.as_deref(), trimmed, normalize_email),
        ),
        phone: errors.take(
            PHONE,
            optional(input.phone.as_deref(), trimmed, normalize_phone),
        ),
        website: errors.take(
            WEBSITE,
            optional(input.website.as_deref(), trimmed, website),
        ),
    };
    if errors.0.is_empty() {
        Ok(valid)
    } else {
        Err(AppError::Validation { fields: errors.0 })
    }
}

pub fn stale_version() -> AppError {
    AppError::Conflict {
        code: STALE_VERSION,
        message: "The profile was changed by someone else".into(),
    }
}

fn refusal(stored: Option<i32>) -> AppError {
    match stored {
        None => AppError::NotFound,
        Some(_) => stale_version(),
    }
}

async fn settle(
    conn: &mut PgConnection,
    tenant: TenantId,
    row: Option<ProfileRow>,
) -> AppResult<OrganizationProfile> {
    if let Some(row) = row {
        return Ok(row.into());
    }
    let stored = sqlx::query_scalar("SELECT profile_version FROM organizations WHERE id = $1")
        .bind(tenant.as_uuid())
        .fetch_optional(conn)
        .await
        .map_err(DbError::from)?;
    Err(refusal(stored))
}

impl Command for UpdateProfile {
    const NAME: &'static str = "org.update_profile";
    const PERMISSION: Permission = Permission::OrgManage;
    type Output = OrganizationProfile;

    fn audit_input(&self) -> Value {
        let profile = match validate(&self.profile) {
            Ok(valid) => json!(valid),
            Err(_) => json!(self.profile),
        };
        json!({ "expected_version": self.expected_version, "profile": profile })
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<OrganizationProfile> {
        let valid = validate(&self.profile)?;
        let address = &valid.address;
        let tenant = ctx.tenant();
        let sql = format!(
            "UPDATE organizations SET legal_name = $3, street = $4, postal_code = $5, city = $6, \
             country_code = $7, vat_number = $8, coc_number = $9, iban = $10, bic = $11, \
             email = $12, phone = $13, website = $14, profile_version = profile_version + 1 \
             WHERE id = $1 AND profile_version = $2 RETURNING {PROFILE_COLUMNS}"
        );
        let row = sqlx::query_as(&sql)
            .bind(tenant.as_uuid())
            .bind(self.expected_version)
            .bind(&valid.legal_name)
            .bind(&address.street)
            .bind(&address.postal_code)
            .bind(&address.city)
            .bind(&address.country_code)
            .bind(&valid.vat_number)
            .bind(&valid.coc_number)
            .bind(&valid.iban)
            .bind(&valid.bic)
            .bind(&valid.email)
            .bind(&valid.phone)
            .bind(&valid.website)
            .fetch_optional(ctx.conn())
            .await
            .map_err(DbError::from)?;
        settle(ctx.conn(), tenant, row).await
    }
}

async fn select_profile(conn: &mut PgConnection) -> AppResult<Option<ProfileRow>> {
    let sql = format!(
        "SELECT {PROFILE_COLUMNS} FROM organizations \
         WHERE id = NULLIF(current_setting('app.tenant_id', true), '')::uuid"
    );
    let row = sqlx::query_as(&sql)
        .fetch_optional(conn)
        .await
        .map_err(DbError::from)?;
    Ok(row)
}

pub async fn load_profile(conn: &mut PgConnection) -> AppResult<ValidProfile> {
    let row = select_profile(conn).await?;
    row.map(ValidProfile::from).ok_or(AppError::NotFound)
}

pub async fn get_profile(db: &Db, tenant: TenantId) -> AppResult<OrganizationProfile> {
    let mut tx = db.tenant_tx(tenant).await?;
    let row = select_profile(tx.conn()).await?;
    tx.commit().await?;
    row.map(OrganizationProfile::from).ok_or(AppError::NotFound)
}
