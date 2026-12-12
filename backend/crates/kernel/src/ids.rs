use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppError;
use crate::codes::INVALID_ROLE;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(transparent)]
pub struct TenantId(Uuid);

impl TenantId {
    pub fn new() -> TenantId {
        TenantId(Uuid::new_v4())
    }

    pub fn from_uuid(uuid: Uuid) -> TenantId {
        TenantId(uuid)
    }

    pub fn as_uuid(&self) -> Uuid {
        self.0
    }
}

impl Default for TenantId {
    fn default() -> TenantId {
        TenantId::new()
    }
}

impl fmt::Display for TenantId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(transparent)]
pub struct UserId(Uuid);

impl UserId {
    pub fn new() -> UserId {
        UserId(Uuid::new_v4())
    }

    pub fn from_uuid(uuid: Uuid) -> UserId {
        UserId(uuid)
    }

    pub fn as_uuid(&self) -> Uuid {
        self.0
    }
}

impl Default for UserId {
    fn default() -> UserId {
        UserId::new()
    }
}

impl fmt::Display for UserId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum MembershipRole {
    Owner,
    Admin,
    Member,
    Bookkeeper,
    ReadOnly,
}

impl MembershipRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            MembershipRole::Owner => "owner",
            MembershipRole::Admin => "admin",
            MembershipRole::Member => "member",
            MembershipRole::Bookkeeper => "bookkeeper",
            MembershipRole::ReadOnly => "readonly",
        }
    }
}

impl FromStr for MembershipRole {
    type Err = AppError;

    fn from_str(value: &str) -> Result<MembershipRole, AppError> {
        match value {
            "owner" => Ok(MembershipRole::Owner),
            "admin" => Ok(MembershipRole::Admin),
            "member" => Ok(MembershipRole::Member),
            "bookkeeper" => Ok(MembershipRole::Bookkeeper),
            "readonly" => Ok(MembershipRole::ReadOnly),
            _ => Err(AppError::BadRequest {
                code: INVALID_ROLE,
                message: format!("Unknown membership role: {value}"),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde::de::IntoDeserializer;
    use serde::de::value::{Error as DeError, StrDeserializer};

    use super::*;

    const TEXT: &str = "67e55044-10b1-426f-9247-bb680e5fe0c8";

    fn uuid() -> Uuid {
        Uuid::parse_str(TEXT).unwrap()
    }

    fn deserializer(text: &str) -> StrDeserializer<'_, DeError> {
        text.into_deserializer()
    }

    #[test]
    fn tenant_id_wraps_a_uuid() {
        let id = TenantId::from_uuid(uuid());
        assert_eq!(id.as_uuid(), uuid());
        assert_eq!(id.to_string(), TEXT);
        let copy = id;
        assert_eq!(copy, id);
    }

    #[test]
    fn tenant_id_new_is_a_fresh_v4_uuid() {
        let first = TenantId::new();
        let second = TenantId::new();
        assert_ne!(first, second);
        assert_eq!(first.as_uuid().get_version_num(), 4);
        assert!(!first.as_uuid().is_nil());
    }

    #[test]
    fn tenant_id_default_is_a_fresh_v4_uuid() {
        let first = TenantId::default();
        assert_ne!(first, TenantId::default());
        assert_eq!(first.as_uuid().get_version_num(), 4);
    }

    #[test]
    fn tenant_id_deserializes_from_a_plain_string() {
        let id = TenantId::deserialize(deserializer(TEXT)).unwrap();
        assert_eq!(id, TenantId::from_uuid(uuid()));
        assert!(TenantId::deserialize(deserializer("not-a-uuid")).is_err());
    }

    #[test]
    fn user_id_wraps_a_uuid() {
        let id = UserId::from_uuid(uuid());
        assert_eq!(id.as_uuid(), uuid());
        assert_eq!(id.to_string(), TEXT);
        let copy = id;
        assert_eq!(copy, id);
    }

    #[test]
    fn user_id_new_is_a_fresh_v4_uuid() {
        let first = UserId::new();
        let second = UserId::new();
        assert_ne!(first, second);
        assert_eq!(first.as_uuid().get_version_num(), 4);
        assert!(!first.as_uuid().is_nil());
    }

    #[test]
    fn user_id_default_is_a_fresh_v4_uuid() {
        let first = UserId::default();
        assert_ne!(first, UserId::default());
        assert_eq!(first.as_uuid().get_version_num(), 4);
    }

    #[test]
    fn user_id_deserializes_from_a_plain_string() {
        let id = UserId::deserialize(deserializer(TEXT)).unwrap();
        assert_eq!(id, UserId::from_uuid(uuid()));
        assert!(UserId::deserialize(deserializer("not-a-uuid")).is_err());
    }

    fn roles() -> [(MembershipRole, &'static str); 5] {
        [
            (MembershipRole::Owner, "owner"),
            (MembershipRole::Admin, "admin"),
            (MembershipRole::Member, "member"),
            (MembershipRole::Bookkeeper, "bookkeeper"),
            (MembershipRole::ReadOnly, "readonly"),
        ]
    }

    #[test]
    fn roles_have_their_strings() {
        for (role, text) in roles() {
            assert_eq!(role.as_str(), text);
        }
    }

    #[test]
    fn roles_parse_from_their_strings() {
        for (role, text) in roles() {
            assert_eq!(text.parse::<MembershipRole>(), Ok(role));
        }
    }

    #[test]
    fn roles_serialize_as_their_strings() {
        for (role, text) in roles() {
            let value = serde_json::to_value(role).unwrap();
            assert_eq!(value, serde_json::Value::String(text.to_string()));
            assert_eq!(value, role.as_str());
        }
    }

    #[test]
    fn roles_round_trip_through_serde() {
        for (role, text) in roles() {
            let json = serde_json::to_string(&role).unwrap();
            assert_eq!(json, format!("\"{text}\""));
            assert_eq!(serde_json::from_str::<MembershipRole>(&json).unwrap(), role);
        }
        for text in ["\"Owner\"", "\"read_only\"", "\"ReadOnly\""] {
            assert!(
                serde_json::from_str::<MembershipRole>(text).is_err(),
                "{text}"
            );
        }
    }

    #[test]
    fn ids_serialize_as_plain_uuid_strings() {
        let text = serde_json::Value::String(TEXT.to_string());
        assert_eq!(
            serde_json::to_value(TenantId::from_uuid(uuid())).unwrap(),
            text
        );
        assert_eq!(
            serde_json::to_value(UserId::from_uuid(uuid())).unwrap(),
            text
        );
    }

    fn schema_of<T: utoipa::PartialSchema>() -> serde_json::Value {
        serde_json::to_value(T::schema()).unwrap()
    }

    #[test]
    fn ids_have_uuid_string_schemas() {
        let expected = serde_json::json!({ "type": "string", "format": "uuid" });
        assert_eq!(schema_of::<TenantId>(), expected);
        assert_eq!(schema_of::<UserId>(), expected);
        assert_eq!(<TenantId as ToSchema>::name(), "TenantId");
        assert_eq!(<UserId as ToSchema>::name(), "UserId");
    }

    #[test]
    fn role_schema_is_a_string_enum_of_the_five_roles() {
        let expected = serde_json::json!({
            "type": "string",
            "enum": ["owner", "admin", "member", "bookkeeper", "readonly"],
        });
        assert_eq!(schema_of::<MembershipRole>(), expected);
        assert_eq!(<MembershipRole as ToSchema>::name(), "MembershipRole");
    }

    #[test]
    fn unknown_roles_are_bad_requests() {
        for text in ["", "Owner", "read_only", "superuser", "owner "] {
            assert_eq!(
                text.parse::<MembershipRole>(),
                Err(AppError::BadRequest {
                    code: INVALID_ROLE,
                    message: format!("Unknown membership role: {text}"),
                })
            );
        }
    }
}
