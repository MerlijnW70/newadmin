use std::collections::HashMap;

use db::DbError;
use kernel::money::{
    Currency, Discount, DocumentInput, LineAmount, Money, MoneyError, Quantity, Totals, UnitPrice,
    VatRate, compute_totals, line_net,
};
use kernel::{AppError, AppResult};
use rust_decimal::Decimal;
use serde::de::DeserializeOwned;
use sqlx::PgConnection;
use sqlx::types::Uuid;

use crate::model::{
    Document, DocumentLine, DocumentRow, DocumentTotals, LINE_COLUMNS, LineRow, LineVat, TierRow,
    VatBreakdown,
};
use crate::source::source_totals;
use crate::tiers::{Tier, effective_unit_price, next_tier};
use crate::validate::vat_category;

pub fn plain(value: Decimal) -> String {
    value.normalize().to_string()
}

fn vat_rate(category: &str, basis_points: i32) -> Result<VatRate, MoneyError> {
    let category = vat_category(category).ok_or(MoneyError::InvalidRate)?;
    let basis_points = u32::try_from(basis_points).map_err(|_| MoneyError::InvalidRate)?;
    VatRate::new(category, basis_points)
}

fn discount(basis_points: Option<i32>) -> Result<Option<Discount>, MoneyError> {
    basis_points
        .map(|value| {
            u32::try_from(value)
                .map(|basis_points| Discount::Percent { basis_points })
                .map_err(|_| MoneyError::InvalidDiscount)
        })
        .transpose()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Priced {
    amount: LineAmount,
    optional: bool,
    tiers: Vec<Tier>,
    effective: UnitPrice,
    next: Option<Tier>,
}

fn tier(row: &TierRow) -> Result<Tier, MoneyError> {
    Ok(Tier {
        from_quantity: Quantity::from_decimal(row.from_quantity)?,
        unit_price: UnitPrice::from_decimal(row.unit_price, Currency::Eur)?,
    })
}

fn priced(row: &LineRow) -> Result<Priced, MoneyError> {
    let quantity = Quantity::from_decimal(row.quantity)?;
    let price = UnitPrice::from_decimal(row.unit_price, Currency::Eur)?;
    let tiers = row.tiers.iter().map(tier).collect::<Result<Vec<_>, _>>()?;
    let effective = effective_unit_price(quantity, price, &tiers);
    Ok(Priced {
        amount: LineAmount {
            net: line_net(quantity, effective)?,
            vat: vat_rate(&row.vat_category, row.vat_basis_points)?,
        },
        optional: row.optional,
        next: next_tier(quantity, &tiers),
        tiers,
        effective,
    })
}

fn amounts(lines: &[Priced], optional: bool) -> Vec<LineAmount> {
    let chosen = lines.iter().filter(|line| line.optional == optional);
    chosen.map(|line| line.amount).collect()
}

fn totals(discount_basis_points: Option<i32>, lines: &[Priced]) -> AppResult<Totals> {
    let input = DocumentInput {
        currency: Currency::Eur,
        lines: amounts(lines, false),
        discount: discount(discount_basis_points)?,
    };
    Ok(compute_totals(&input)?)
}

fn optional_net(lines: &[Priced]) -> AppResult<String> {
    let nets = amounts(lines, true).into_iter().map(|amount| amount.net);
    Ok(Money::sum(nets, Currency::Eur)?.to_plain_string())
}

fn price_all(lines: &[LineRow]) -> AppResult<Vec<Priced>> {
    Ok(lines.iter().map(priced).collect::<Result<Vec<_>, _>>()?)
}

pub(crate) fn payable_amount(discount: Option<i32>, lines: &[LineRow]) -> AppResult<Money> {
    Ok(totals(discount, &price_all(lines)?)?.payable)
}

pub(crate) fn payable(discount_basis_points: Option<i32>, lines: &[LineRow]) -> AppResult<String> {
    Ok(payable_amount(discount_basis_points, lines)?.to_plain_string())
}

fn totals_view(totals: &Totals) -> DocumentTotals {
    DocumentTotals {
        lines_net: totals.lines_net.to_plain_string(),
        allowance_total: totals.allowance_total.to_plain_string(),
        tax_exclusive: totals.tax_exclusive.to_plain_string(),
        vat_total: totals.vat_total.to_plain_string(),
        payable: totals.payable.to_plain_string(),
        breakdown: totals
            .breakdown
            .iter()
            .map(|group| VatBreakdown {
                category: group.rate.category().code().into(),
                basis_points: group.rate.basis_points(),
                lines_net: group.lines_net.to_plain_string(),
                allowance: group.allowance.to_plain_string(),
                taxable: group.taxable.to_plain_string(),
                tax: group.tax.to_plain_string(),
            })
            .collect(),
    }
}

fn line_view(row: LineRow, priced: &Priced) -> DocumentLine {
    let amount = priced.amount;
    DocumentLine {
        id: row.id,
        position: row.position,
        quantity: plain(row.quantity),
        unit: row.unit,
        unit_price: plain(row.unit_price),
        vat: LineVat {
            category: amount.vat.category().code().into(),
            basis_points: amount.vat.basis_points(),
        },
        net: amount.net.to_plain_string(),
        description: row.description,
        kind: row.kind,
        optional: row.optional,
        tiers: priced.tiers.iter().map(Tier::view).collect(),
        effective_unit_price: plain(priced.effective.amount()),
        next_tier: priced.next.as_ref().map(Tier::view),
    }
}

fn snapshot<T: DeserializeOwned>(text: Option<String>) -> AppResult<Option<T>> {
    text.map(|text| serde_json::from_str(&text))
        .transpose()
        .map_err(|error| AppError::Internal(format!("stored snapshot is invalid: {error}")))
}

pub(crate) fn build(row: DocumentRow, lines: Vec<LineRow>) -> AppResult<Document> {
    let priced = price_all(&lines)?;
    let totals = totals(row.discount_basis_points, &priced)?;
    let discount_basis_points =
        discount(row.discount_basis_points)?.map(|Discount::Percent { basis_points }| basis_points);
    let source_totals = source_totals(&row);
    Ok(Document {
        id: row.id,
        kind: row.kind,
        status: row.status,
        client_id: row.client_id,
        locale: row.locale,
        currency: row.currency,
        discount_basis_points,
        notes: row.notes,
        buyer_reference: row.buyer_reference,
        lines: lines
            .into_iter()
            .zip(&priced)
            .map(|(line, priced)| line_view(line, priced))
            .collect(),
        totals: totals_view(&totals),
        source_totals,
        optional_lines_net: optional_net(&priced)?,
        number: row.number,
        issue_date: row.issue_date,
        due_date: row.due_date,
        valid_until: row.valid_until,
        issued_at: row.issued_at,
        seller: snapshot(row.seller)?,
        buyer: snapshot(row.buyer)?,
        related: None,
        credit_notes: Vec::new(),
        credited_total: None,
        open_total: None,
        converted_to: None,
        created_at: row.created_at,
        updated_at: row.updated_at,
        version: row.version,
    })
}

pub(crate) fn attach_tiers(lines: &mut [LineRow], tiers: Vec<TierRow>) {
    let mut grouped: HashMap<Uuid, Vec<TierRow>> = HashMap::new();
    for tier in tiers {
        grouped.entry(tier.line_id).or_default().push(tier);
    }
    for line in lines {
        line.tiers = grouped.remove(&line.id).unwrap_or_default();
    }
}

pub(crate) async fn load_lines(conn: &mut PgConnection, ids: &[Uuid]) -> AppResult<Vec<LineRow>> {
    let sql = format!(
        "SELECT {LINE_COLUMNS} FROM document_lines WHERE document_id = ANY($1) \
         ORDER BY document_id, position"
    );
    let mut rows: Vec<LineRow> = sqlx::query_as(&sql)
        .bind(ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(DbError::from)?;
    let line_ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
    let tiers = sqlx::query_as(
        "SELECT line_id, from_quantity, unit_price FROM document_line_tiers \
         WHERE line_id = ANY($1) ORDER BY line_id, from_quantity",
    )
    .bind(line_ids)
    .fetch_all(conn)
    .await
    .map_err(DbError::from)?;
    attach_tiers(&mut rows, tiers);
    Ok(rows)
}

pub use crate::relation::load_document;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::BuyerSnapshot;
    use crate::unit::Unit;
    use kernel::Locale;
    use serde_json::json;
    use std::str::FromStr;

    fn dec(text: &str) -> Decimal {
        Decimal::from_str(text).unwrap()
    }

    fn line(position: i32, quantity: &str, price: &str, vat: (&str, i32)) -> LineRow {
        LineRow {
            id: Uuid::from_u128(position as u128),
            document_id: Uuid::from_u128(99),
            position,
            description: format!("Line {position}"),
            quantity: dec(quantity),
            unit: Unit::Piece,
            unit_price: dec(price),
            vat_category: vat.0.into(),
            vat_basis_points: vat.1,
            kind: "item".into(),
            optional: false,
            tiers: Vec::new(),
        }
    }

    fn row(discount: Option<i32>) -> DocumentRow {
        DocumentRow {
            id: Uuid::from_u128(99),
            kind: "quote".into(),
            status: "draft".into(),
            client_id: Uuid::from_u128(5),
            locale: Locale::En,
            currency: "EUR".into(),
            discount_basis_points: discount,
            notes: Some("n".into()),
            buyer_reference: None,
            number: None,
            issue_date: None,
            due_date: None,
            valid_until: None,
            issued_at: None,
            seller: None,
            buyer: None,
            source_tax_exclusive: None,
            source_vat_total: None,
            source_payable: None,
            created_at: "c".into(),
            updated_at: "u".into(),
            version: 4,
        }
    }

    #[test]
    fn plain_trims_trailing_zeros_and_keeps_a_leading_digit() {
        let cases = [
            ("2500000.0000", "2500000"),
            ("0.0125", "0.0125"),
            ("0.5000", "0.5"),
            ("1.2300", "1.23"),
            ("0.0000", "0"),
            ("-0.0000", "0"),
            ("-2.5000", "-2.5"),
            ("10", "10"),
        ];
        for (raw, shown) in cases {
            assert_eq!(plain(dec(raw)), shown, "{raw}");
        }
    }

    #[test]
    fn the_worked_example_builds_the_full_view() {
        let lines = vec![
            line(1, "1.0000", "100.0000", ("S", 2100)),
            line(2, "2.0000", "25.0000", ("S", 900)),
            line(3, "1.0000", "10.0000", ("Z", 0)),
        ];
        let document = build(row(Some(500)), lines).unwrap();
        let value = serde_json::to_value(&document).unwrap();
        let group = |c: &str, p: u32, n: &str, a: &str, t: &str, x: &str| {
            json!({ "category": c, "basis_points": p, "lines_net": n, "allowance": a,
                    "taxable": t, "tax": x })
        };
        let expected = json!({
            "lines_net": "160.00",
            "allowance_total": "8.00",
            "tax_exclusive": "152.00",
            "vat_total": "24.23",
            "payable": "176.23",
            "breakdown": [
                group("S", 2100, "100.00", "5.00", "95.00", "19.95"),
                group("S", 900, "50.00", "2.50", "47.50", "4.28"),
                group("Z", 0, "10.00", "0.50", "9.50", "0.00"),
            ],
        });
        assert_eq!(value["totals"], expected);
        assert_eq!(
            value["lines"][1],
            json!({
                "id": Uuid::from_u128(2).to_string(),
                "position": 2,
                "description": "Line 2",
                "quantity": "2",
                "unit": "piece",
                "unit_price": "25",
                "vat": { "category": "S", "basis_points": 900 },
                "net": "50.00",
                "kind": "item",
                "optional": false,
                "tiers": [],
                "effective_unit_price": "25",
                "next_tier": null,
            })
        );
        let mut head = value.clone();
        let object = head.as_object_mut().unwrap();
        object.remove("lines");
        object.remove("totals");
        let expected = json!({
            "id": Uuid::from_u128(99).to_string(),
            "kind": "quote",
            "status": "draft",
            "client_id": Uuid::from_u128(5).to_string(),
            "locale": "en",
            "currency": "EUR",
            "discount_basis_points": 500,
            "notes": "n", "buyer_reference": null,
            "optional_lines_net": "0.00", "source_totals": null,
            "number": null,
            "issue_date": null,
            "due_date": null,
            "valid_until": null,
            "issued_at": null,
            "seller": null,
            "buyer": null,
            "related": null, "credit_notes": [], "credited_total": null, "open_total": null,
            "converted_to": null,
            "created_at": "c",
            "updated_at": "u",
            "version": 4,
        });
        assert_eq!(head, expected);
        let lines = vec![line(1, "2500000", "0.0125", ("S", 2100))];
        assert_eq!(payable(Some(500), &lines).unwrap(), "35921.88");
    }

    #[test]
    fn snapshots_parse_or_fail_as_internal_errors() {
        let buyer = json!({ "name": "B", "kind": "person", "address": { "street": null,
            "postal_code": null, "city": null, "country_code": "NL" }, "vat_number": null,
            "coc_number": null, "email": null });
        let parsed: Option<BuyerSnapshot> = snapshot(Some(buyer.to_string())).unwrap();
        assert_eq!(serde_json::to_value(parsed).unwrap(), buyer);
        assert_eq!(snapshot::<BuyerSnapshot>(None), Ok(None));
        let broken = snapshot::<BuyerSnapshot>(Some("{}".into())).unwrap_err();
        assert_eq!(broken.code(), "internal");
    }

    #[test]
    fn an_empty_document_has_zero_totals() {
        let document = build(row(None), Vec::new()).unwrap();
        assert_eq!(document.discount_basis_points, None);
        assert!(document.lines.is_empty());
        let totals = &document.totals;
        let amounts = [
            &totals.lines_net,
            &totals.allowance_total,
            &totals.tax_exclusive,
            &totals.vat_total,
            &totals.payable,
        ];
        assert_eq!(amounts, ["0.00"; 5]);
        assert!(totals.breakdown.is_empty());
        assert_eq!(payable(None, &[]).unwrap(), "0.00");
        assert_eq!(document.optional_lines_net, "0.00");
    }

    fn tier(line: u128, quantity: &str, price: &str) -> TierRow {
        TierRow {
            line_id: Uuid::from_u128(line),
            from_quantity: dec(quantity),
            unit_price: dec(price),
        }
    }

    #[test]
    fn tiers_price_the_line_and_optional_lines_stay_out_of_the_totals() {
        let mut lines = vec![
            line(1, "250", "1.00", ("S", 2100)),
            line(2, "1", "50.00", ("S", 2100)),
            line(3, "1", "40.00", ("S", 2100)),
            line(4, "1", "-20.00", ("S", 2100)),
        ];
        lines[1].optional = true;
        lines[2].optional = true;
        lines[3].kind = "discount".into();
        let tiers = vec![
            tier(1, "100", "0.90"),
            tier(1, "1000", "0.75"),
            tier(9, "1", "0.01"),
        ];
        attach_tiers(&mut lines, tiers);
        assert_eq!(lines[1].tiers, Vec::new());
        let document = build(row(None), lines.clone()).unwrap();
        let value = serde_json::to_value(&document).unwrap();
        let first = &value["lines"][0];
        let both = json!([
            { "from_quantity": "100", "unit_price": "0.9" },
            { "from_quantity": "1000", "unit_price": "0.75" },
        ]);
        assert_eq!(first["tiers"], both);
        assert_eq!(first["effective_unit_price"], "0.9");
        assert_eq!(first["unit_price"], "1");
        assert_eq!(first["net"], "225.00");
        assert_eq!(first["next_tier"], both[1]);
        assert_eq!(value["lines"][1]["optional"], true);
        assert_eq!(value["lines"][1]["net"], "50.00");
        assert_eq!(value["lines"][3]["kind"], "discount");
        assert_eq!(value["lines"][3]["net"], "-20.00");
        assert_eq!(value["optional_lines_net"], "90.00");
        assert_eq!(value["totals"]["lines_net"], "205.00");
        assert_eq!(value["totals"]["payable"], "248.05");
        assert_eq!(payable(None, &lines).unwrap(), "248.05");
        lines[0].tiers.push(tier(1, "0.00001", "1"));
        assert_eq!(
            payable(None, &lines).unwrap_err().code(),
            "invalid_quantity"
        );
        lines[0].tiers = vec![tier(1, "100", "0.00001")];
        assert_eq!(build(row(None), lines).unwrap_err().code(), "invalid_price");
    }

    #[test]
    fn stored_values_outside_the_money_rules_are_refused() {
        assert_eq!(vat_rate("X", 0), Err(MoneyError::InvalidRate));
        assert_eq!(vat_rate("S", -1), Err(MoneyError::InvalidRate));
        assert_eq!(vat_rate("Z", 900), Err(MoneyError::InvalidRate));
        assert_eq!(
            vat_rate("AE", 0),
            VatRate::new(kernel::money::VatCategory::ReverseCharge, 0)
        );
        assert_eq!(discount(Some(-1)), Err(MoneyError::InvalidDiscount));
        assert_eq!(
            discount(Some(10_000)),
            Ok(Some(Discount::Percent {
                basis_points: 10_000
            }))
        );
        assert_eq!(discount(None), Ok(None));
        let bad = vec![line(1, "1", "1", ("S", 0))];
        assert_eq!(build(row(None), bad).unwrap_err().code(), "invalid_rate");
        let bad = vec![line(1, "0.00001", "1", ("S", 2100))];
        assert_eq!(payable(None, &bad).unwrap_err().code(), "invalid_quantity");
        let bad = vec![line(1, "1", "0.00001", ("S", 2100))];
        assert_eq!(payable(None, &bad).unwrap_err().code(), "invalid_price");
        let too_much = payable(Some(10_001), &[]).unwrap_err().code();
        assert_eq!(too_much, "invalid_discount");
        let negative = build(row(Some(-5)), Vec::new()).unwrap_err().code();
        assert_eq!(negative, "invalid_discount");
    }
}
