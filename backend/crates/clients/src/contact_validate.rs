use kernel::codes::INVALID_LENGTH;
use kernel::contact::normalize_phone;
use kernel::email::normalize_email;
use kernel::{AppResult, FieldError};

use crate::codes::CONTACT_ROLE_NEEDS_EMAIL;
use crate::contact::{ContactInput, ValidContact};
use crate::validate::{EMAIL, Errors, NAME, PHONE, Spec, name, optional, text, trimmed};

pub const MAX_JOB_TITLE_CHARS: usize = 100;

const JOB_TITLE: Spec = ("job_title", INVALID_LENGTH, "Job title is too long");
const ROLE: Spec = (
    "email",
    CONTACT_ROLE_NEEDS_EMAIL,
    "A contact who receives invoices, quotes or reminders needs an email address",
);

pub fn validate_contact(input: &ContactInput) -> AppResult<ValidContact> {
    let mut errors = Errors(Vec::new());
    let email = optional(input.email.as_deref(), trimmed, |v| normalize_email(&v));
    let blank_email = email == Some(None);
    let valid = ValidContact {
        name: errors.take(NAME, name(&input.name)),
        job_title: errors.take(
            JOB_TITLE,
            text(input.job_title.as_deref(), MAX_JOB_TITLE_CHARS),
        ),
        email: errors.take(EMAIL, email),
        phone: errors.take(
            PHONE,
            optional(input.phone.as_deref(), trimmed, |v| normalize_phone(&v)),
        ),
        receives_invoices: input.receives_invoices,
        receives_quotes: input.receives_quotes,
        receives_reminders: input.receives_reminders,
    };
    if blank_email && valid.has_role() {
        let (field, code, message) = ROLE;
        errors.0.push(FieldError::new(field, code, message));
    }
    errors.finish(valid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kernel::AppError;

    fn s(value: &str) -> Option<String> {
        Some(value.to_string())
    }

    fn with(edit: impl Fn(&mut ContactInput)) -> ContactInput {
        let mut input = ContactInput {
            name: "Ann".into(),
            ..ContactInput::default()
        };
        edit(&mut input);
        input
    }

    fn found(edit: impl Fn(&mut ContactInput)) -> Vec<(String, &'static str, String)> {
        let Err(AppError::Validation { fields }) = validate_contact(&with(edit)) else {
            panic!("must fail")
        };
        fields
            .into_iter()
            .map(|f| (f.field, f.code.as_str(), f.message))
            .collect()
    }

    fn one(spec: Spec) -> Vec<(String, &'static str, String)> {
        vec![(spec.0.into(), spec.1.as_str(), spec.2.into())]
    }

    #[test]
    fn full_input_is_normalized() {
        let input = ContactInput {
            name: "  Ann  ".into(),
            job_title: s(" Buyer "),
            email: s(" Ann@Example.COM "),
            phone: s(" +31 20 "),
            receives_invoices: true,
            receives_quotes: true,
            receives_reminders: true,
        };
        let expected = ValidContact {
            name: "Ann".into(),
            job_title: s("Buyer"),
            email: s("ann@example.com"),
            phone: s("+31 20"),
            receives_invoices: true,
            receives_quotes: true,
            receives_reminders: true,
        };
        assert_eq!(validate_contact(&input), Ok(expected));
    }

    #[test]
    fn blank_optional_fields_become_none() {
        let valid = validate_contact(&with(|i| {
            i.job_title = s(" ");
            i.email = s("  ");
            i.phone = s("");
        }));
        let expected = ValidContact {
            name: "Ann".into(),
            ..ValidContact::default()
        };
        assert_eq!(valid, Ok(expected));
    }

    #[test]
    fn lengths_are_checked() {
        let longest = "t".repeat(100);
        let valid = validate_contact(&with(|i| i.job_title = s(&format!(" {longest} "))));
        assert_eq!(valid.unwrap().job_title, Some(longest));
        assert_eq!(found(|i| i.job_title = s(&"t".repeat(101))), one(JOB_TITLE));
        assert_eq!(found(|i| i.name = " ".into()), one(NAME));
        assert_eq!(found(|i| i.name = "n".repeat(201)), one(NAME));
        assert_eq!(found(|i| i.email = s("x")), one(EMAIL));
        assert_eq!(found(|i| i.phone = s("12a")), one(PHONE));
    }

    #[test]
    fn e5_every_role_needs_an_email() {
        let setters: [fn(&mut ContactInput); 3] = [
            |i| i.receives_invoices = true,
            |i| i.receives_quotes = true,
            |i| i.receives_reminders = true,
        ];
        for set in setters {
            assert_eq!(found(set), one(ROLE));
            let blank = found(|i| {
                set(i);
                i.email = s("  ");
            });
            assert_eq!(blank, one(ROLE));
            let bad = found(|i| {
                set(i);
                i.email = s("x");
            });
            assert_eq!(bad, one(EMAIL));
            let valid = validate_contact(&with(|i| {
                set(i);
                i.email = s("ann@example.com");
            }));
            assert!(valid.is_ok());
        }
        assert_eq!(ROLE.1.as_str(), "contact_role_needs_email");
    }

    #[test]
    fn every_field_error_is_collected_in_order() {
        let fields = found(|i| {
            i.name = String::new();
            i.job_title = s(&"t".repeat(101));
            i.email = s("x");
            i.phone = s("x");
        });
        let fields: Vec<&str> = fields.iter().map(|(f, _, _)| f.as_str()).collect();
        assert_eq!(fields, ["name", "job_title", "email", "phone"]);
        let role = found(|i| {
            i.name = String::new();
            i.receives_quotes = true;
        });
        let role: Vec<&str> = role.iter().map(|(_, c, _)| *c).collect();
        assert_eq!(role, ["invalid_length", "contact_role_needs_email"]);
    }
}
