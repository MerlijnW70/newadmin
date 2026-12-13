use std::ops::RangeInclusive;

use utoipa::openapi::schema::{KnownFormat, Object, ObjectBuilder, SchemaFormat, Type};

pub const MIN_PASSWORD_CHARS: usize = 12;
pub const MAX_PASSWORD_CHARS: usize = 128;
pub const MIN_NAME_CHARS: usize = 1;
pub const MAX_DISPLAY_NAME_CHARS: usize = 120;
pub const MAX_ORGANIZATION_NAME_CHARS: usize = org::MAX_NAME_CHARS;

pub const PASSWORD_CHARS: RangeInclusive<usize> = MIN_PASSWORD_CHARS..=MAX_PASSWORD_CHARS;
pub const DISPLAY_NAME_CHARS: RangeInclusive<usize> = MIN_NAME_CHARS..=MAX_DISPLAY_NAME_CHARS;
pub const ORGANIZATION_NAME_CHARS: RangeInclusive<usize> =
    MIN_NAME_CHARS..=MAX_ORGANIZATION_NAME_CHARS;

fn text(chars: RangeInclusive<usize>) -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .min_length(Some(*chars.start()))
        .max_length(Some(*chars.end()))
}

pub fn password_schema() -> Object {
    text(PASSWORD_CHARS)
        .format(Some(SchemaFormat::KnownFormat(KnownFormat::Password)))
        .build()
}

pub fn display_name_schema() -> Object {
    text(DISPLAY_NAME_CHARS).build()
}

pub fn organization_name_schema() -> Object {
    text(ORGANIZATION_NAME_CHARS).build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn value_of(object: Object) -> Value {
        serde_json::to_value(object).unwrap()
    }

    #[test]
    fn the_limits_have_their_values() {
        assert_eq!(PASSWORD_CHARS, 12..=128);
        assert_eq!(DISPLAY_NAME_CHARS, 1..=120);
        assert_eq!(ORGANIZATION_NAME_CHARS, 1..=120);
    }

    #[test]
    fn the_schemas_publish_the_limits() {
        assert_eq!(
            value_of(password_schema()),
            json!({ "type": "string", "format": "password", "minLength": 12, "maxLength": 128 })
        );
        assert_eq!(
            value_of(display_name_schema()),
            json!({ "type": "string", "minLength": 1, "maxLength": 120 })
        );
        assert_eq!(
            value_of(organization_name_schema()),
            json!({ "type": "string", "minLength": 1, "maxLength": 120 })
        );
    }
}
