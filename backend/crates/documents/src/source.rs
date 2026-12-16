use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::model::DocumentRow;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[schema(
    description = "Totals as issued by the source system; authoritative for imported documents"
)]
pub struct DocumentSourceTotals {
    pub tax_exclusive: String,
    pub vat_total: String,
    pub payable: String,
}

fn cents(value: Decimal) -> String {
    let mut value = value;
    value.rescale(2);
    value.to_string()
}

pub(crate) fn source_totals(row: &DocumentRow) -> Option<DocumentSourceTotals> {
    Some(DocumentSourceTotals {
        tax_exclusive: cents(row.source_tax_exclusive?),
        vat_total: cents(row.source_vat_total?),
        payable: cents(row.source_payable?),
    })
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use kernel::Locale;
    use sqlx::types::Uuid;

    use super::*;

    fn dec(text: &str) -> Option<Decimal> {
        Some(Decimal::from_str(text).unwrap())
    }

    fn row(
        tax_exclusive: Option<Decimal>,
        vat: Option<Decimal>,
        payable: Option<Decimal>,
    ) -> DocumentRow {
        DocumentRow {
            id: Uuid::from_u128(1),
            kind: crate::kind::DocumentKind::Invoice,
            status: crate::kind::DocumentStatus::Imported,
            client_id: Uuid::from_u128(2),
            locale: Locale::Nl,
            currency: "EUR".into(),
            discount_basis_points: None,
            notes: None,
            buyer_reference: None,
            subject: None,
            intro: None,
            number: Some("2026010007".into()),
            issue_date: None,
            due_date: None,
            valid_until: None,
            issued_at: None,
            seller: None,
            buyer: None,
            source_tax_exclusive: tax_exclusive,
            source_vat_total: vat,
            source_payable: payable,
            created_at: "c".into(),
            updated_at: "u".into(),
            version: 1,
        }
    }

    #[test]
    fn stored_source_totals_become_two_decimal_strings() {
        let found = source_totals(&row(dec("3000.00"), dec("630.5"), dec("-3630")));
        let expected = DocumentSourceTotals {
            tax_exclusive: "3000.00".into(),
            vat_total: "630.50".into(),
            payable: "-3630.00".into(),
        };
        assert_eq!(found, Some(expected));
    }

    #[test]
    fn source_totals_need_every_column() {
        let one = dec("1.00");
        for (a, b, c) in [
            (None, one, one),
            (one, None, one),
            (one, one, None),
            (None, None, None),
        ] {
            assert_eq!(source_totals(&row(a, b, c)), None);
        }
    }
}
