use commands::{Command, CommandCtx, DomainEvent, SubjectType, after_state, topics};
use db::DbError;
use documents::codes::PACKAGE_QUANTITY_NOT_A_TIER;
use documents::extras::QUOTE;
use documents::{CONVERTED_FROM, Document, INVOICE, Tier, TierMode, load_document};
use kernel::money::{Currency, Quantity, UnitPrice};
use kernel::{AppError, AppResult, Permission};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use sqlx::types::Uuid;
use utoipa::ToSchema;

use crate::codes::{ALREADY_CONVERTED, UNKNOWN_LINE};
use crate::copy::{Lines, Package, check_source, copy_header, copy_lines};
use crate::issue::document_event;

pub const ACCEPTED: &str = "accepted";
pub const CONVERTED_ONCE: &str = "documents_converted_once_key";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PackageChoice {
    pub line_id: Uuid,
    pub quantity: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ConvertQuote {
    pub id: Uuid,
    pub expected_version: i32,
    pub include_optional: Option<Vec<Uuid>>,
    pub packages: Option<Vec<PackageChoice>>,
}

pub fn already_converted() -> AppError {
    AppError::Conflict {
        code: ALREADY_CONVERTED,
        message: "The quote was already converted to an invoice".into(),
    }
}

pub fn unknown_line() -> AppError {
    AppError::invalid(
        "include_optional",
        UNKNOWN_LINE,
        "Only optional lines of this quote can be included",
    )
}

pub fn unknown_package() -> AppError {
    AppError::invalid(
        "packages",
        UNKNOWN_LINE,
        "Only package lines of this quote can be chosen",
    )
}

pub fn not_a_package() -> AppError {
    AppError::invalid(
        "packages",
        PACKAGE_QUANTITY_NOT_A_TIER,
        "Choose one of the package quantities",
    )
}

fn package(choice: &PackageChoice, offered: &[(Uuid, Tier)]) -> AppResult<Package> {
    let tiers: Vec<Tier> = offered
        .iter()
        .filter(|(line_id, _)| *line_id == choice.line_id)
        .map(|(_, tier)| *tier)
        .collect();
    if tiers.is_empty() {
        return Err(unknown_package());
    }
    let quantity = Quantity::parse(&choice.quantity).map_err(|_| not_a_package())?;
    let tier = tiers
        .into_iter()
        .find(|tier| tier.from_quantity == quantity);
    let tier = tier.ok_or_else(not_a_package)?;
    Ok(Package {
        line_id: choice.line_id,
        tier,
    })
}

pub fn choose_packages(
    choices: &[PackageChoice],
    offered: &[(Uuid, Tier)],
) -> AppResult<Vec<Package>> {
    let mut chosen: Vec<Package> = Vec::new();
    for choice in choices {
        let package = package(choice, offered)?;
        chosen.retain(|earlier| earlier.line_id != package.line_id);
        chosen.push(package);
    }
    Ok(chosen)
}

fn stored_tier(row: (Uuid, String, String)) -> AppResult<(Uuid, Tier)> {
    let (line_id, quantity, price) = row;
    let invalid = |_| AppError::Internal("stored package tier is invalid".into());
    let tier = Tier {
        from_quantity: Quantity::parse(&quantity).map_err(invalid)?,
        unit_price: UnitPrice::parse(&price, Currency::Eur).map_err(invalid)?,
    };
    Ok((line_id, tier))
}

async fn package_tiers(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<(Uuid, Tier)>> {
    let rows: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT l.id, t.from_quantity::text, t.unit_price::text FROM document_lines l \
         JOIN document_line_tiers t ON t.line_id = l.id \
         WHERE l.document_id = $1 AND l.tier_mode = $2",
    )
    .bind(id)
    .bind(TierMode::Package.as_str())
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    rows.into_iter().map(stored_tier).collect()
}

pub fn ensure_optional(chosen: &[Uuid], optional: &[Uuid]) -> AppResult<()> {
    if chosen.iter().all(|id| optional.contains(id)) {
        Ok(())
    } else {
        Err(unknown_line())
    }
}

pub fn converted_once(constraint: Option<&str>, error: DbError) -> AppError {
    if constraint == Some(CONVERTED_ONCE) {
        already_converted()
    } else {
        error.into()
    }
}

fn insert_error(error: sqlx::Error) -> AppError {
    let constraint = match &error {
        sqlx::Error::Database(database) => database.constraint().map(String::from),
        _ => None,
    };
    converted_once(constraint.as_deref(), DbError::from(error))
}

async fn optional_lines(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<Uuid>> {
    let ids =
        sqlx::query_scalar("SELECT id FROM document_lines WHERE document_id = $1 AND optional")
            .bind(id)
            .fetch_all(conn)
            .await
            .map_err(DbError::from)?;
    Ok(ids)
}

impl Command for ConvertQuote {
    const NAME: &'static str = "documents.convert_quote";
    const PERMISSION: Permission = Permission::DocumentsWrite;
    type Output = Document;

    fn audit_output(output: &Document) -> Option<Value> {
        after_state(output)
    }

    fn audit_subject(output: &Document) -> Option<(SubjectType, Uuid)> {
        Some((SubjectType::Document, output.id))
    }

    fn events(output: &Document) -> Vec<DomainEvent> {
        let payload = json!({
            "quote_id": output.related.as_ref().map(|related| related.id),
            "invoice_id": output.id,
        });
        document_event(topics::QUOTE_CONVERTED, output, payload)
    }

    async fn run(self, ctx: &mut CommandCtx<'_>) -> AppResult<Document> {
        let conn = ctx.conn();
        check_source(&mut *conn, self.id, self.expected_version, QUOTE, ACCEPTED).await?;
        let chosen = self.include_optional.unwrap_or_default();
        ensure_optional(&chosen, &optional_lines(&mut *conn, self.id).await?)?;
        let choices = self.packages.unwrap_or_default();
        let packages = choose_packages(&choices, &package_tiers(&mut *conn, self.id).await?)?;
        let invoice = copy_header(&mut *conn, self.id, INVOICE, CONVERTED_FROM)
            .await
            .map_err(insert_error)?;
        let lines = Lines::Chosen(&chosen, &packages);
        copy_lines(&mut *conn, self.id, invoice, lines).await?;
        load_document(conn, invoice).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_optional_lines_of_the_quote_can_be_chosen() {
        let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        assert_eq!(ensure_optional(&[], &[]), Ok(()));
        assert_eq!(ensure_optional(&[b], &[b, c]), Ok(()));
        assert_eq!(ensure_optional(&[c, b, c], &[b, c]), Ok(()));
        assert_eq!(ensure_optional(&[a], &[b, c]), Err(unknown_line()));
        assert_eq!(ensure_optional(&[b, a], &[b, c]), Err(unknown_line()));
        let AppError::Validation { fields } = unknown_line() else {
            unreachable!()
        };
        let found: Vec<_> = fields
            .iter()
            .map(|f| (f.field.as_str(), f.code.as_str()))
            .collect();
        assert_eq!(found, [("include_optional", "unknown_line")]);
    }

    #[test]
    fn the_unique_index_means_already_converted() {
        let duplicate = || DbError::UniqueViolation("duplicate".into());
        assert_eq!(
            converted_once(Some(CONVERTED_ONCE), duplicate()),
            already_converted()
        );
        assert_eq!(
            converted_once(Some("documents_number_key"), duplicate()).code(),
            "conflict"
        );
        assert_eq!(converted_once(None, duplicate()).code(), "conflict");
        assert_eq!(already_converted().code(), "already_converted");
        assert_eq!(already_converted().status_code(), 409);
        assert_eq!(ACCEPTED, "accepted");
    }

    fn tier(from: &str, price: &str) -> Tier {
        Tier {
            from_quantity: Quantity::parse(from).unwrap(),
            unit_price: UnitPrice::parse(price, Currency::Eur).unwrap(),
        }
    }

    fn choice(line_id: Uuid, quantity: &str) -> PackageChoice {
        PackageChoice {
            line_id,
            quantity: quantity.into(),
        }
    }

    #[test]
    fn package_choices_must_name_a_package_of_a_package_line() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let offered = [
            (a, tier("500", "95")),
            (a, tier("1000", "135")),
            (b, tier("10", "20")),
        ];
        let picked = |line_id, tier| Package { line_id, tier };
        assert_eq!(choose_packages(&[], &offered), Ok(Vec::new()));
        let chosen = choose_packages(&[choice(a, "500.00"), choice(b, "10")], &offered);
        let expected = vec![picked(a, tier("500", "95")), picked(b, tier("10", "20"))];
        assert_eq!(chosen, Ok(expected));
        let again = choose_packages(&[choice(a, "500"), choice(a, "1000")], &offered);
        assert_eq!(again, Ok(vec![picked(a, tier("1000", "135"))]));
        let other = choose_packages(&[choice(Uuid::from_u128(3), "500")], &offered);
        assert_eq!(other, Err(unknown_package()));
        for quantity in ["1200", "10", "x", "-500"] {
            let refused = choose_packages(&[choice(a, quantity)], &offered);
            assert_eq!(refused, Err(not_a_package()), "{quantity}");
        }
        let field = |error: AppError| {
            let AppError::Validation { fields } = error else {
                unreachable!()
            };
            let found = fields.into_iter().map(|f| (f.field, f.code.as_str()));
            found.collect::<Vec<_>>()
        };
        let unknown = [("packages".to_string(), "unknown_line")];
        assert_eq!(field(unknown_package()), unknown);
        let not_a_tier = [("packages".to_string(), "package_quantity_not_a_tier")];
        assert_eq!(field(not_a_package()), not_a_tier);
    }

    #[test]
    fn stored_package_tiers_parse_or_fail_as_internal_errors() {
        let id = Uuid::from_u128(4);
        let row = |quantity: &str, price: &str| (id, quantity.to_string(), price.to_string());
        let parsed = stored_tier(row("1000.0000", "135.0000"));
        assert_eq!(parsed, Ok((id, tier("1000", "135"))));
        let invalid = AppError::Internal("stored package tier is invalid".into());
        assert_eq!(stored_tier(row("x", "135")), Err(invalid.clone()));
        assert_eq!(stored_tier(row("1000", "x")), Err(invalid));
    }
}
