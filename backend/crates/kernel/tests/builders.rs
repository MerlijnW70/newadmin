#![cfg(test)]

use kernel::codes::{REQUIRED, STALE_VERSION};
use kernel::{Actor, ActorKind, AppError, FieldError, UserId};
use uuid::Uuid;

#[test]
fn e1_invalid_equals_the_old_validation_literal() {
    let built = AppError::invalid("email", REQUIRED, "Email is required");
    let literal = AppError::Validation {
        fields: vec![FieldError {
            field: "email".into(),
            code: REQUIRED,
            detail: None,
            message: "Email is required".into(),
        }],
    };
    assert_eq!(built, literal);
    assert_eq!(built.status_code(), 422);
    assert_eq!(built.code(), "validation_failed");
    let owned = AppError::invalid(
        String::from("email"),
        REQUIRED,
        String::from("Email is required"),
    );
    assert_eq!(owned, literal);
}

#[test]
fn e1_field_errors_equal_the_old_literals() {
    let plain = FieldError::new("name", REQUIRED, "Name is required");
    assert_eq!(
        plain,
        FieldError {
            field: "name".into(),
            code: REQUIRED,
            detail: None,
            message: "Name is required".into(),
        }
    );
    assert_eq!(plain.wire_code(), "required");
    let detailed = FieldError::with_detail("file", REQUIRED, "Klant land", "Missing column");
    assert_eq!(
        detailed,
        FieldError {
            field: "file".into(),
            code: REQUIRED,
            detail: Some("Klant land"),
            message: "Missing column".into(),
        }
    );
    assert_eq!(detailed.wire_code(), "required:Klant land");
}

#[test]
fn e1_stale_version_equals_the_old_conflicts() {
    let client = AppError::stale_version("client");
    assert_eq!(
        client,
        AppError::Conflict {
            code: STALE_VERSION,
            message: "The client was changed by someone else".into(),
        }
    );
    assert_eq!(client.status_code(), 409);
    assert_eq!(client.code(), "stale_version");
    for (noun, message) in [
        ("document", "The document was changed by someone else"),
        (
            "numbering series",
            "The numbering series was changed by someone else",
        ),
        ("profile", "The profile was changed by someone else"),
        ("proposal", "The proposal was changed by someone else"),
        (
            "reminder policy",
            "The reminder policy was changed by someone else",
        ),
    ] {
        let expected = AppError::Conflict {
            code: STALE_VERSION,
            message: message.into(),
        };
        assert_eq!(AppError::stale_version(noun), expected, "{noun}");
    }
}

#[test]
fn a_human_actor_equals_the_old_literal() {
    let user = UserId::from_uuid(Uuid::from_u128(7));
    assert_eq!(
        Actor::human(user),
        Actor {
            user_id: user,
            kind: ActorKind::Human,
        }
    );
}
