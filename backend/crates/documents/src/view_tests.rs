use super::*;
use crate::model::BuyerSnapshot;
use crate::tiers::TierMode;
use crate::unit::Unit;
use kernel::Locale;
use serde_json::json;
use std::str::FromStr;

fn dec(text: &str) -> Decimal {
    Decimal::from_str(text).unwrap()
}

fn line(position: i32, quantity: &str, price: &str, vat: (&str, i32)) -> LineRow {
    LineRow {
        id: Uuid::from_u128(u128::try_from(position).unwrap()),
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
        details: None,
        period_start: None,
        period_end: None,
        period_label: None,
        tier_mode: TierMode::Unit,
        tiers: Vec::new(),
    }
}

fn row(discount: Option<i32>) -> DocumentRow {
    DocumentRow {
        id: Uuid::from_u128(99),
        kind: crate::kind::DocumentKind::Quote,
        status: crate::kind::DocumentStatus::Draft,
        client_id: Uuid::from_u128(5),
        locale: Locale::En,
        currency: "EUR".into(),
        discount_basis_points: discount,
        notes: Some("n".into()),
        buyer_reference: None,
        subject: Some("Garden plan".into()),
        intro: Some("Line one\nLine two".into()),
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
    let document = build(row(Some(500)), None, lines).unwrap();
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
            "details": null,
            "period": null,
            "tier_mode": "unit",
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
        "subject": "Garden plan", "intro": "Line one\nLine two",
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
    let document = build(row(None), None, Vec::new()).unwrap();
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
    let document = build(row(None), None, lines.clone()).unwrap();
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
    assert_eq!(
        build(row(None), None, lines).unwrap_err().code(),
        "invalid_price"
    );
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
    assert_eq!(
        build(row(None), None, bad).unwrap_err().code(),
        "invalid_rate"
    );
    let bad = vec![line(1, "0.00001", "1", ("S", 2100))];
    assert_eq!(payable(None, &bad).unwrap_err().code(), "invalid_quantity");
    let bad = vec![line(1, "1", "0.00001", ("S", 2100))];
    assert_eq!(payable(None, &bad).unwrap_err().code(), "invalid_price");
    let too_much = payable(Some(10_001), &[]).unwrap_err().code();
    assert_eq!(too_much, "invalid_discount");
    let negative = build(row(Some(-5)), None, Vec::new()).unwrap_err().code();
    assert_eq!(negative, "invalid_discount");
}

#[test]
fn finalized_documents_show_their_stored_totals_and_drafts_recompute() {
    let lines = vec![line(1, "2", "50.00", ("S", 2100))];
    let fresh = computed(None, &lines).unwrap();
    assert_eq!(fresh.totals.payable, "121.00");
    assert_eq!(fresh.optional_net, "0.00");
    let mut stored_totals = fresh.clone();
    stored_totals.totals.payable = "99.99".into();
    stored_totals.optional_net = "1.00".into();
    let text = serde_json::to_string(&stored_totals).unwrap();
    let mut issued = row(None);
    issued.status = crate::kind::DocumentStatus::Issued;
    let document = build(issued.clone(), Some(text.clone()), lines.clone()).unwrap();
    assert_eq!(document.totals, stored_totals.totals);
    assert_eq!(document.optional_lines_net, "1.00");
    assert_eq!(document.lines[0].net, "100.00");
    let draft = build(row(None), Some(text), lines.clone()).unwrap();
    assert_eq!(draft.totals, fresh.totals);
    let missing = build(issued, None, lines).unwrap_err();
    assert_eq!(missing, crate::frozen::missing_totals());
}

#[test]
fn computed_totals_match_the_draft_view() {
    let mut lines = vec![
        line(1, "250", "1.00", ("S", 2100)),
        line(2, "1", "50.00", ("S", 900)),
        line(3, "3", "40.00", ("Z", 0)),
    ];
    lines[1].optional = true;
    attach_tiers(&mut lines, vec![tier(1, "100", "0.90")]);
    let document = build(row(Some(250)), None, lines.clone()).unwrap();
    let frozen = computed(Some(250), &lines).unwrap();
    assert_eq!(frozen.totals, document.totals);
    assert_eq!(frozen.optional_net, document.optional_lines_net);
    assert_eq!(frozen.optional_net, "50.00");
    assert_eq!(frozen.totals.payable, "382.44");
    assert_eq!(
        computed(Some(-1), &lines).unwrap_err().code(),
        "invalid_discount"
    );
}

fn many(groups: &[(usize, &str, (&str, i32))]) -> Vec<LineRow> {
    let mut lines = Vec::new();
    for (count, price, vat) in groups {
        for _ in 0..*count {
            let position = i32::try_from(lines.len()).unwrap() + 1;
            lines.push(line(position, "1", price, *vat));
        }
    }
    lines
}

#[test]
fn limits_cover_every_line_net_and_the_totals() {
    let max = "999999999.99";
    let over = "1000000000.00";
    let ok = |lines: &[LineRow]| within_limits(None, lines);
    assert_eq!(ok(&many(&[(1, max, ("Z", 0))])), Ok(true));
    assert_eq!(ok(&many(&[(1, &format!("-{max}"), ("Z", 0))])), Ok(true));
    assert_eq!(ok(&many(&[(1, &format!("-{over}"), ("Z", 0))])), Ok(false));
    let mut optional = many(&[(1, over, ("Z", 0))]);
    optional[0].optional = true;
    assert_eq!(ok(&optional), Ok(false));
    let netted = many(&[(1, over, ("Z", 0)), (1, "-500000000.00", ("Z", 0))]);
    assert_eq!(ok(&netted), Ok(false));
    let sum = many(&[(1, "600000000.00", ("Z", 0)), (1, "400000000.00", ("Z", 0))]);
    assert_eq!(ok(&sum), Ok(false));
    assert_eq!(within_limits(Some(100), &sum), Ok(true));
    let exclusive = many(&[
        (5, max, ("Z", 0)),
        (1, "500000000.00", ("Z", 0)),
        (4, &format!("-{max}"), ("S", 2100)),
    ]);
    assert_eq!(ok(&exclusive), Ok(false));
    let vat = many(&[(5, max, ("S", 2100)), (6, &format!("-{max}"), ("Z", 0))]);
    assert_eq!(ok(&vat), Ok(false));
    let payable = many(&[(1, "900000000.00", ("S", 2100))]);
    assert_eq!(ok(&payable), Ok(false));
    let fine = many(&[(1, "500000000.00", ("S", 2100))]);
    assert_eq!(ok(&fine), Ok(true));
    let huge = [line(1, "1000000000", "100000000", ("Z", 0))];
    assert_eq!(ok(&huge), Err(MoneyError::Overflow));
    let bad = [line(1, "1", "1", ("X", 0))];
    assert_eq!(ok(&bad), Err(MoneyError::InvalidRate));
    assert_eq!(
        within_limits(Some(-1), &fine),
        Err(MoneyError::InvalidDiscount)
    );
}

fn tier_row(line: u128, from: &str, price: &str) -> TierRow {
    TierRow {
        line_id: Uuid::from_u128(line),
        from_quantity: dec(from),
        unit_price: dec(price),
    }
}

#[test]
fn package_lines_details_and_periods_reach_the_view() {
    let mut package = line(1, "1000.0000", "135.0000", ("S", 2100));
    package.tier_mode = TierMode::Package;
    package.details = Some("Both sides".into());
    package.period_start = Some("2026-03-01".into());
    package.period_end = Some("2026-03-31".into());
    package.period_label = Some("Periode".into());
    let mut dated = line(2, "1.0000", "10.0000", ("S", 2100));
    dated.period_start = Some("2026-03-05".into());
    let mut lines = vec![package, dated];
    let tiers = vec![
        tier_row(1, "500.0000", "95.0000"),
        tier_row(1, "1000.0000", "135.0000"),
        tier_row(1, "2500.0000", "195.0000"),
    ];
    attach_tiers(&mut lines, tiers);
    let document = build(row(None), None, lines.clone()).unwrap();
    let value = serde_json::to_value(&document.lines).unwrap();
    assert_eq!(value[0]["net"], "135.00");
    assert_eq!(value[0]["effective_unit_price"], "0.135");
    assert_eq!(value[0]["next_tier"]["from_quantity"], "2500");
    assert_eq!(value[0]["tier_mode"], "package");
    assert_eq!(value[0]["details"], "Both sides");
    let period = json!({ "start": "2026-03-01", "end": "2026-03-31", "label": "Periode" });
    assert_eq!(value[0]["period"], period);
    let single = json!({ "start": "2026-03-05", "end": null, "label": null });
    assert_eq!(value[1]["period"], single);
    assert_eq!(value[1]["tier_mode"], "unit");
    assert_eq!(document.totals.lines_net, "145.00");
    assert_eq!(document.totals.vat_total, "30.45");
    lines[0].quantity = dec("1200");
    assert_eq!(
        build(row(None), None, lines).unwrap_err().code(),
        "invalid_quantity"
    );
}
