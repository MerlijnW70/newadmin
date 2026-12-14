use kernel::Locale;
use serde::{Deserialize, Serialize};
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::contact::Contact;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct Address {
    pub street: Option<String>,
    pub postal_code: Option<String>,
    pub city: Option<String>,
    pub country_code: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct Client {
    pub id: Uuid,
    pub kind: String,
    pub name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub vat_number: Option<String>,
    pub coc_number: Option<String>,
    pub address: Address,
    pub payment_term_days: i32,
    pub notes: Option<String>,
    pub document_locale: Locale,
    #[schema(format = DateTime)]
    pub archived_at: Option<String>,
    #[schema(format = DateTime)]
    pub created_at: String,
    #[schema(format = DateTime)]
    pub updated_at: String,
    pub version: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contacts: Option<Vec<Contact>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AddressInput {
    pub street: Option<String>,
    pub postal_code: Option<String>,
    pub city: Option<String>,
    pub country_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ClientInput {
    pub kind: String,
    pub name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub vat_number: Option<String>,
    pub coc_number: Option<String>,
    #[serde(default)]
    pub address: AddressInput,
    pub payment_term_days: Option<i32>,
    pub notes: Option<String>,
    pub document_locale: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ValidAddress {
    pub street: Option<String>,
    pub postal_code: Option<String>,
    pub city: Option<String>,
    pub country_code: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ValidClient {
    pub kind: String,
    pub name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub vat_number: Option<String>,
    pub coc_number: Option<String>,
    pub address: ValidAddress,
    pub payment_term_days: i32,
    pub notes: Option<String>,
    pub document_locale: Option<Locale>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ClientPage {
    pub clients: Vec<Client>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub(crate) struct ClientRow {
    pub(crate) id: Uuid,
    pub(crate) kind: String,
    pub(crate) name: String,
    pub(crate) email: Option<String>,
    pub(crate) phone: Option<String>,
    pub(crate) vat_number: Option<String>,
    pub(crate) coc_number: Option<String>,
    pub(crate) street: Option<String>,
    pub(crate) postal_code: Option<String>,
    pub(crate) city: Option<String>,
    pub(crate) country_code: String,
    pub(crate) payment_term_days: i32,
    pub(crate) notes: Option<String>,
    #[sqlx(try_from = "String")]
    pub(crate) document_locale: Locale,
    pub(crate) archived_at: Option<String>,
    pub(crate) created_at: String,
    pub(crate) updated_at: String,
    pub(crate) version: i32,
    pub(crate) sort_key: String,
}

pub(crate) const CLIENT_COLUMNS: &str = "id, kind, name, email::text AS email, phone, \
     vat_number, coc_number, street, postal_code, city, country_code, payment_term_days, notes, \
     document_locale, \
     to_char(archived_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS archived_at, \
     to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS created_at, \
     to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS updated_at, \
     version, lower(name) AS sort_key";

impl From<ClientRow> for Client {
    fn from(row: ClientRow) -> Client {
        Client {
            id: row.id,
            kind: row.kind,
            name: row.name,
            email: row.email,
            phone: row.phone,
            vat_number: row.vat_number,
            coc_number: row.coc_number,
            address: Address {
                street: row.street,
                postal_code: row.postal_code,
                city: row.city,
                country_code: row.country_code,
            },
            payment_term_days: row.payment_term_days,
            notes: row.notes,
            document_locale: row.document_locale,
            archived_at: row.archived_at,
            created_at: row.created_at,
            updated_at: row.updated_at,
            version: row.version,
            contacts: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row() -> ClientRow {
        ClientRow {
            id: Uuid::from_u128(1),
            kind: "company".into(),
            name: "Acme".into(),
            email: Some("a@b.nl".into()),
            phone: Some("+31 20".into()),
            vat_number: Some("NL123456789B01".into()),
            coc_number: Some("12345678".into()),
            street: Some("Main 1".into()),
            postal_code: Some("1234 AB".into()),
            city: Some("Amsterdam".into()),
            country_code: "NL".into(),
            payment_term_days: 14,
            notes: Some("n".into()),
            document_locale: Locale::En,
            archived_at: Some("a".into()),
            created_at: "c".into(),
            updated_at: "u".into(),
            version: 3,
            sort_key: "acme".into(),
        }
    }

    #[test]
    fn rows_serialize_with_a_nested_address() {
        let client = Client::from(row());
        assert_eq!(
            serde_json::to_value(&client).unwrap(),
            json!({
                "id": Uuid::from_u128(1).to_string(),
                "kind": "company",
                "name": "Acme",
                "email": "a@b.nl",
                "phone": "+31 20",
                "vat_number": "NL123456789B01",
                "coc_number": "12345678",
                "address": {
                    "street": "Main 1",
                    "postal_code": "1234 AB",
                    "city": "Amsterdam",
                    "country_code": "NL",
                },
                "payment_term_days": 14,
                "notes": "n",
                "document_locale": "en",
                "archived_at": "a",
                "created_at": "c",
                "updated_at": "u",
                "version": 3,
            })
        );
    }

    #[test]
    fn inputs_default_their_optional_parts() {
        let input: ClientInput =
            serde_json::from_value(json!({ "kind": "person", "name": "Ann" })).unwrap();
        assert_eq!(input.address, AddressInput::default());
        assert_eq!(input.payment_term_days, None);
        assert_eq!(input.email, None);
        assert_eq!(input.document_locale, None);
    }
}
