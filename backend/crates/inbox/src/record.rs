use commands::topics::INBOX_FIELDS_RECORDED;
use commands::{Command, CommandCtx, DomainEvent};
use db::DbError;
use kernel::Code;
use kernel::date::Date;
use kernel::{AppError, AppResult, FieldError, Permission};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::types::{Json, Uuid};
use utoipa::ToSchema;

use crate::checks::{check, currency_valid};
use crate::fields::DocumentFields;
use crate::query::{InboxDocument, fetch_document, known};
use crate::store::{MANUAL, PENDING_EXTRACTION, RECEIVED};
use crate::ubl_read::{CREDIT_NOTE, INVOICE, is_decimal};

pub const RECORD_COMMAND: &str = "inbox.record_fields";
pub const NOT_PENDING: Code = Code::new("inbox_fields_not_pending");
pub const EXTRACTION_ORIGIN: &str = "extraction";
pub const AI_SOURCE: &str = "ai";
pub use kernel::codes::INVALID_DATE;
pub use kernel::codes::INVALID_KIND;
pub use kernel::codes::INVALID_LENGTH;
pub const INVALID_CURRENCY: Code = Code::new("invalid_currency");
pub use kernel::codes::INVALID_AMOUNT;
pub use kernel::codes::INVALID_COUNT;
pub use kernel::codes::INVALID_QUANTITY;
pub const MAX_NUMBER: usize = 100;
pub const MAX_SUPPLIER_NAME: usize = 200;
pub const MAX_LINES: usize = 500;
pub const MAX_DESCRIPTION: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RecordInboxFields {
    pub inbox_id: Uuid,
    pub fields: DocumentFields,
}

const UPDATE_SQL: &str = "UPDATE inbox_documents SET status = $3, check_failures = $4, \
     kind = $5, number = $6, issue_date = $7::date, due_date = $8::date, currency = $9, \
     supplier_name = $10, supplier_vat = $11, supplier_coc = $12, payee_iban = $13, \
     tax_exclusive_cents = $14, tax_cents = $15, tax_inclusive_cents = $16, \
     payable_cents = $17, lines = $18, fields_source = $19, fields_by = $20, \
     fields_at = now() WHERE id = $1 AND status = $2 RETURNING id";

struct Errors(Vec<FieldError>);

impl Errors {
    fn require(&mut self, valid: bool, field: String, code: Code, message: &str) {
        if !valid {
            self.0.push(FieldError {
                field,
                code,
                detail: None,
                message: message.into(),
            });
        }
    }

    fn length(&mut self, field: String, text: &str, max: usize) {
        let valid = (1..=max).contains(&text.chars().count());
        let message = format!("Must be 1 to {max} characters");
        self.require(valid, field, INVALID_LENGTH, &message);
    }
}

fn amounts(fields: &DocumentFields) -> [(&'static str, i64); 5] {
    [
        ("line_extension_cents", fields.line_extension_cents),
        ("tax_exclusive_cents", fields.tax_exclusive_cents),
        ("tax_cents", fields.tax_cents),
        ("tax_inclusive_cents", fields.tax_inclusive_cents),
        ("payable_cents", fields.payable_cents),
    ]
}

pub fn validate(fields: &DocumentFields) -> AppResult<()> {
    let mut errors = Errors(Vec::new());
    let kind = [INVOICE, CREDIT_NOTE].contains(&fields.kind.as_str());
    let kind_message = "Kind must be invoice or credit_note";
    errors.require(kind, "kind".into(), INVALID_KIND, kind_message);
    errors.length("number".into(), &fields.number, MAX_NUMBER);
    let date_message = "Must be a valid date as YYYY-MM-DD";
    let issue_date = Date::parse(&fields.issue_date).is_some();
    errors.require(issue_date, "issue_date".into(), INVALID_DATE, date_message);
    let due_date = fields
        .due_date
        .as_deref()
        .is_none_or(|text| Date::parse(text).is_some());
    errors.require(due_date, "due_date".into(), INVALID_DATE, date_message);
    let currency = currency_valid(&fields.currency);
    let currency_message = "Currency must be three upper-case letters";
    errors.require(
        currency,
        "currency".into(),
        INVALID_CURRENCY,
        currency_message,
    );
    errors.length(
        "supplier_name".into(),
        &fields.supplier_name,
        MAX_SUPPLIER_NAME,
    );
    for (field, cents) in amounts(fields) {
        let message = "Amount must be zero or more";
        errors.require(cents >= 0, field.into(), INVALID_AMOUNT, message);
    }
    let count = (1..=MAX_LINES).contains(&fields.lines.len());
    let count_message = format!("There must be 1 to {MAX_LINES} lines");
    errors.require(count, "lines".into(), INVALID_COUNT, &count_message);
    for (index, line) in fields.lines.iter().enumerate() {
        let description = format!("lines[{index}].description");
        errors.length(description, &line.description, MAX_DESCRIPTION);
        let quantity = format!("lines[{index}].quantity");
        let message = "Quantity must be a decimal number";
        errors.require(
            is_decimal(&line.quantity),
            quantity,
            INVALID_QUANTITY,
            message,
        );
    }
    if errors.0.is_empty() {
        Ok(())
    } else {
        Err(AppError::Validation { fields: errors.0 })
    }
}

pub fn not_pending() -> AppError {
    AppError::Conflict {
        code: NOT_PENDING,
        message: "Only documents waiting for extraction can get their fields".into(),
    }
}

impl Command for RecordInboxFields {
    const NAME: &'static str = RECORD_COMMAND;
    const PERMISSION: Permission = Permission::DocumentsWrite;
    type Output = InboxDocument;

    fn events(output: &InboxDocument) -> Vec<DomainEvent> {
        vec![DomainEvent {
            topic: INBOX_FIELDS_RECORDED,
            subject: None,
            payload: json!({ "inbox_id": output.id }),
        }]
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<InboxDocument> {
        let fields = &self.fields;
        validate(fields)?;
        let failures = check(fields);
        let user = ctx.actor().user_id;
        let source = match ctx.origin() {
            Some(EXTRACTION_ORIGIN) => AI_SOURCE,
            _ => MANUAL,
        };
        let query = sqlx::query_scalar(UPDATE_SQL)
            .bind(self.inbox_id)
            .bind(PENDING_EXTRACTION)
            .bind(RECEIVED)
            .bind(
                failures
                    .iter()
                    .map(|code| code.as_str())
                    .collect::<Vec<_>>(),
            )
            .bind(&fields.kind)
            .bind(&fields.number)
            .bind(&fields.issue_date)
            .bind(&fields.due_date)
            .bind(&fields.currency)
            .bind(&fields.supplier_name)
            .bind(&fields.supplier_vat)
            .bind(&fields.supplier_coc)
            .bind(&fields.payee_iban)
            .bind(fields.tax_exclusive_cents)
            .bind(fields.tax_cents)
            .bind(fields.tax_inclusive_cents)
            .bind(fields.payable_cents)
            .bind(Json(&fields.lines))
            .bind(source)
            .bind(user.as_uuid());
        let updated: Option<Uuid> = query
            .fetch_optional(ctx.conn())
            .await
            .map_err(DbError::from)?;
        if updated.is_none() {
            return Err(match known(ctx.conn(), self.inbox_id).await? {
                true => not_pending(),
                false => AppError::NotFound,
            });
        }
        fetch_document(ctx.conn(), self.inbox_id).await
    }
}

#[cfg(test)]
mod tests {
    use kernel::{AppError, FieldError};

    use super::*;
    use crate::store::UBL;
    use crate::ubl_read::ReadLine;

    fn line(description: &str, quantity: &str, cents: i64) -> ReadLine {
        ReadLine {
            description: description.into(),
            quantity: quantity.into(),
            line_extension_cents: cents,
        }
    }

    fn fields() -> DocumentFields {
        DocumentFields {
            kind: "invoice".into(),
            number: "SUP-2026-0201".into(),
            issue_date: "2026-05-04".into(),
            due_date: Some("2026-06-03".into()),
            currency: "EUR".into(),
            supplier_name: "Fictional Paper BV".into(),
            supplier_vat: Some("BE0123456749".into()),
            supplier_coc: Some("0123456749".into()),
            payee_iban: Some("DE89370400440532013000".into()),
            lines: vec![
                line("Fictional paper", "3", 9000),
                line("Fictional ink", "0.5", 1000),
            ],
            line_extension_cents: 10000,
            tax_exclusive_cents: 10000,
            tax_cents: 2100,
            tax_inclusive_cents: 12100,
            payable_cents: 12100,
        }
    }

    fn error(field: &str, code: Code, message: &str) -> FieldError {
        FieldError {
            field: field.into(),
            code,
            detail: None,
            message: message.into(),
        }
    }

    fn field_errors(fields: &DocumentFields) -> Vec<(String, Code)> {
        let Err(AppError::Validation { fields }) = validate(fields) else {
            return Vec::new();
        };
        let errors = fields.into_iter();
        errors.map(|error| (error.field, error.code)).collect()
    }

    fn one(field: &str, code: Code) -> Vec<(String, Code)> {
        vec![(field.to_string(), code)]
    }

    #[test]
    fn r3_names_and_limits_are_fixed() {
        assert_eq!(RECORD_COMMAND, "inbox.record_fields");
        assert_eq!(NOT_PENDING, "inbox_fields_not_pending");
        assert_eq!((UBL, MANUAL), ("ubl", "manual"));
        assert_eq!(
            (MAX_NUMBER, MAX_SUPPLIER_NAME, MAX_LINES, MAX_DESCRIPTION),
            (100, 200, 500, 500)
        );
        let codes = [
            INVALID_KIND,
            INVALID_LENGTH,
            INVALID_DATE,
            INVALID_CURRENCY,
            INVALID_AMOUNT,
            INVALID_COUNT,
            INVALID_QUANTITY,
        ];
        let names = [
            "invalid_kind",
            "invalid_length",
            "invalid_date",
            "invalid_currency",
            "invalid_amount",
            "invalid_count",
            "invalid_quantity",
        ];
        assert_eq!(codes, names);
    }

    type Change = fn(&mut DocumentFields);

    const VALID: [Change; 12] = [
        |_| {},
        |f| f.kind = "credit_note".into(),
        |f| f.number = "N".into(),
        |f| f.number = "é".repeat(100),
        |f| f.due_date = None,
        |f| f.issue_date = "2028-02-29".into(),
        |f| f.supplier_name = "S".into(),
        |f| f.supplier_name = "ü".repeat(200),
        |f| (f.lines[0].description, f.lines[1].description) = ("D".into(), "ö".repeat(500)),
        |f| f.lines[0].quantity = "-1.25".into(),
        |f| f.lines = vec![line("Fictional", "1", 0); 500],
        |f| {
            f.line_extension_cents = 0;
            f.tax_exclusive_cents = 0;
            f.tax_cents = 0;
            f.tax_inclusive_cents = 0;
            f.payable_cents = 0;
        },
    ];

    const INVALID: [(Change, &str, Code); 23] = [
        (|f| f.kind = "quote".into(), "kind", INVALID_KIND),
        (|f| f.kind = "Invoice".into(), "kind", INVALID_KIND),
        (|f| f.number = String::new(), "number", INVALID_LENGTH),
        (|f| f.number = "n".repeat(101), "number", INVALID_LENGTH),
        (
            |f| f.issue_date = "2026-02-30".into(),
            "issue_date",
            INVALID_DATE,
        ),
        (
            |f| f.issue_date = "04-05-2026".into(),
            "issue_date",
            INVALID_DATE,
        ),
        (
            |f| f.due_date = Some("2026-13-01".into()),
            "due_date",
            INVALID_DATE,
        ),
        (
            |f| f.due_date = Some(String::new()),
            "due_date",
            INVALID_DATE,
        ),
        (|f| f.currency = "Eur".into(), "currency", INVALID_CURRENCY),
        (|f| f.currency = "EURO".into(), "currency", INVALID_CURRENCY),
        (
            |f| f.supplier_name = String::new(),
            "supplier_name",
            INVALID_LENGTH,
        ),
        (
            |f| f.supplier_name = "s".repeat(201),
            "supplier_name",
            INVALID_LENGTH,
        ),
        (
            |f| f.line_extension_cents = -1,
            "line_extension_cents",
            INVALID_AMOUNT,
        ),
        (
            |f| f.tax_exclusive_cents = -1,
            "tax_exclusive_cents",
            INVALID_AMOUNT,
        ),
        (|f| f.tax_cents = -1, "tax_cents", INVALID_AMOUNT),
        (
            |f| f.tax_inclusive_cents = -1,
            "tax_inclusive_cents",
            INVALID_AMOUNT,
        ),
        (
            |f| f.payable_cents = i64::MIN,
            "payable_cents",
            INVALID_AMOUNT,
        ),
        (|f| f.lines = Vec::new(), "lines", INVALID_COUNT),
        (
            |f| f.lines = vec![line("Fictional", "1", 0); 501],
            "lines",
            INVALID_COUNT,
        ),
        (
            |f| f.lines[1].description = String::new(),
            "lines[1].description",
            INVALID_LENGTH,
        ),
        (
            |f| f.lines[0].description = "d".repeat(501),
            "lines[0].description",
            INVALID_LENGTH,
        ),
        (
            |f| f.lines[1].quantity = "1,5".into(),
            "lines[1].quantity",
            INVALID_QUANTITY,
        ),
        (
            |f| f.lines[0].quantity = String::new(),
            "lines[0].quantity",
            INVALID_QUANTITY,
        ),
    ];

    #[test]
    fn r3_each_field_is_validated_at_its_bounds() {
        for (index, change) in VALID.into_iter().enumerate() {
            let mut valid = fields();
            change(&mut valid);
            assert_eq!(validate(&valid), Ok(()), "valid case {index}");
        }
        for (index, (change, field, code)) in INVALID.into_iter().enumerate() {
            let mut invalid = fields();
            change(&mut invalid);
            assert_eq!(
                field_errors(&invalid),
                one(field, code),
                "invalid case {index}"
            );
        }
    }

    #[test]
    fn r3_every_invalid_field_is_reported_with_its_message() {
        let invalid = DocumentFields {
            kind: "receipt".into(),
            number: String::new(),
            issue_date: "2026-1-1".into(),
            due_date: Some("tomorrow".into()),
            currency: "eu".into(),
            supplier_name: String::new(),
            lines: vec![line("", "x", 0)],
            line_extension_cents: -1,
            ..fields()
        };
        let expected = vec![
            error("kind", INVALID_KIND, "Kind must be invoice or credit_note"),
            error("number", INVALID_LENGTH, "Must be 1 to 100 characters"),
            error(
                "issue_date",
                INVALID_DATE,
                "Must be a valid date as YYYY-MM-DD",
            ),
            error(
                "due_date",
                INVALID_DATE,
                "Must be a valid date as YYYY-MM-DD",
            ),
            error(
                "currency",
                INVALID_CURRENCY,
                "Currency must be three upper-case letters",
            ),
            error(
                "supplier_name",
                INVALID_LENGTH,
                "Must be 1 to 200 characters",
            ),
            error(
                "line_extension_cents",
                INVALID_AMOUNT,
                "Amount must be zero or more",
            ),
            error(
                "lines[0].description",
                INVALID_LENGTH,
                "Must be 1 to 500 characters",
            ),
            error(
                "lines[0].quantity",
                INVALID_QUANTITY,
                "Quantity must be a decimal number",
            ),
        ];
        assert_eq!(
            validate(&invalid),
            Err(AppError::Validation { fields: expected })
        );
        let empty = DocumentFields {
            lines: Vec::new(),
            ..fields()
        };
        let expected = vec![error(
            "lines",
            INVALID_COUNT,
            "There must be 1 to 500 lines",
        )];
        assert_eq!(
            validate(&empty),
            Err(AppError::Validation { fields: expected })
        );
    }
}
