use serde::{Deserialize, Serialize};
use sqlx::types::Uuid;
use utoipa::ToSchema;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema, sqlx::FromRow)]
pub struct Contact {
    pub id: Uuid,
    pub client_id: Uuid,
    pub name: String,
    pub job_title: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub is_primary: bool,
    pub receives_invoices: bool,
    pub receives_quotes: bool,
    pub receives_reminders: bool,
    #[schema(format = DateTime)]
    pub created_at: String,
    #[schema(format = DateTime)]
    pub updated_at: String,
    pub version: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ContactInput {
    pub name: String,
    pub job_title: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    #[serde(default)]
    pub receives_invoices: bool,
    #[serde(default)]
    pub receives_quotes: bool,
    #[serde(default)]
    pub receives_reminders: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ValidContact {
    pub name: String,
    pub job_title: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub receives_invoices: bool,
    pub receives_quotes: bool,
    pub receives_reminders: bool,
}

impl ValidContact {
    pub fn has_role(&self) -> bool {
        self.receives_invoices || self.receives_quotes || self.receives_reminders
    }
}

pub(crate) const CONTACT_COLUMNS: &str = "id, client_id, name, job_title, email::text AS email, \
     phone, is_primary, receives_invoices, receives_quotes, receives_reminders, \
     to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS created_at, \
     to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS updated_at, \
     version";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn inputs_default_their_roles_to_false() {
        let input: ContactInput = serde_json::from_value(json!({ "name": "Ann" })).unwrap();
        let expected = ContactInput {
            name: "Ann".into(),
            ..ContactInput::default()
        };
        assert_eq!(input, expected);
    }

    #[test]
    fn any_single_role_counts_as_a_role() {
        let none = ValidContact::default();
        assert!(!none.has_role());
        let roles = [
            ValidContact {
                receives_invoices: true,
                ..ValidContact::default()
            },
            ValidContact {
                receives_quotes: true,
                ..ValidContact::default()
            },
            ValidContact {
                receives_reminders: true,
                ..ValidContact::default()
            },
        ];
        for valid in roles {
            assert!(valid.has_role(), "{valid:?}");
        }
    }
}
