use db::DbError;
use documents::DocumentStatus;
use documents::{BuyerSnapshot, Document, SellerSnapshot, SnapshotAddress};
use kernel::iban::format_iban_display;
use kernel::{AppError, AppResult};
use org::ValidProfile;
use sqlx::PgConnection;
use sqlx::types::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct ClientRow {
    pub name: String,
    pub kind: String,
    pub street: Option<String>,
    pub postal_code: Option<String>,
    pub city: Option<String>,
    pub country_code: String,
    pub vat_number: Option<String>,
    pub coc_number: Option<String>,
    pub email: Option<String>,
    pub archived: bool,
}

pub async fn load_client(conn: &mut PgConnection, id: Uuid) -> AppResult<ClientRow> {
    let row: Option<ClientRow> = sqlx::query_as(
        "SELECT name, kind, street, postal_code, city, country_code, vat_number, coc_number, \
         email::text AS email, archived_at IS NOT NULL AS archived FROM clients WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(DbError::from)?;
    row.ok_or(AppError::NotFound)
}

pub fn seller(profile: &ValidProfile) -> SellerSnapshot {
    let address = &profile.address;
    SellerSnapshot {
        legal_name: profile.legal_name.clone().unwrap_or_default(),
        address: SnapshotAddress {
            street: address.street.clone(),
            postal_code: address.postal_code.clone(),
            city: address.city.clone(),
            country_code: address.country_code.clone(),
        },
        vat_number: profile.vat_number.clone(),
        coc_number: profile.coc_number.clone(),
        iban: profile.iban.as_deref().map(format_iban_display),
        bic: profile.bic.clone(),
        email: profile.email.clone(),
        phone: profile.phone.clone(),
        website: profile.website.clone(),
    }
}

pub fn buyer(client: &ClientRow) -> BuyerSnapshot {
    BuyerSnapshot {
        name: client.name.clone(),
        kind: client.kind.clone(),
        address: SnapshotAddress {
            street: client.street.clone(),
            postal_code: client.postal_code.clone(),
            city: client.city.clone(),
            country_code: client.country_code.clone(),
        },
        vat_number: client.vat_number.clone(),
        coc_number: client.coc_number.clone(),
        email: client.email.clone(),
    }
}

pub async fn parties_for(
    conn: &mut PgConnection,
    document: &Document,
) -> AppResult<(SellerSnapshot, BuyerSnapshot)> {
    if document.status != DocumentStatus::Draft
        && let (Some(seller), Some(buyer)) = (&document.seller, &document.buyer)
    {
        return Ok((seller.clone(), buyer.clone()));
    }
    let profile = org::load_profile(&mut *conn).await?;
    let client = load_client(conn, document.client_id).await?;
    Ok((seller(&profile), buyer(&client)))
}
