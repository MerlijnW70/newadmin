use super::*;
use crate::model::{DocumentTotals, VatBreakdown};
use serde_json::json;

fn totals() -> FrozenTotals {
    FrozenTotals {
        totals: DocumentTotals {
            lines_net: "100.00".into(),
            allowance_total: "0.00".into(),
            tax_exclusive: "100.00".into(),
            vat_total: "21.00".into(),
            payable: "121.00".into(),
            breakdown: vec![VatBreakdown {
                category: "S".into(),
                basis_points: 2100,
                lines_net: "100.00".into(),
                allowance: "0.00".into(),
                taxable: "100.00".into(),
                tax: "21.00".into(),
            }],
        },
        optional_net: "0.00".into(),
    }
}

fn row() -> AcceptanceRow {
    let line = Uuid::from_u128(7);
    (
        "Ann Example".into(),
        Some("ann@example.com".into()),
        "manual".into(),
        "2026-03-02T09:00:00.000000Z".into(),
        Some(Uuid::from_u128(3)),
        json!([line]).to_string(),
        json!([{ "line_id": line, "quantity": "500" }]).to_string(),
        serde_json::to_string(&totals()).unwrap(),
    )
}

#[test]
fn channels_have_their_stored_names() {
    assert_eq!(AcceptanceChannel::Manual.as_str(), "manual");
    assert_eq!(AcceptanceChannel::Portal.as_str(), "portal");
    for channel in [AcceptanceChannel::Manual, AcceptanceChannel::Portal] {
        assert_eq!(AcceptanceChannel::parse(channel.as_str()), Some(channel));
        let text = serde_json::to_value(channel).unwrap();
        assert_eq!(text, json!(channel.as_str()));
    }
    assert_eq!(AcceptanceChannel::parse("mail"), None);
    assert_eq!(AcceptanceChannel::parse("Manual"), None);
}

#[test]
fn stored_rows_become_acceptances() {
    let acceptance = acceptance_of(row()).unwrap();
    let expected = QuoteAcceptance {
        signer_name: "Ann Example".into(),
        signer_email: Some("ann@example.com".into()),
        channel: AcceptanceChannel::Manual,
        accepted_at: "2026-03-02T09:00:00.000000Z".into(),
        recorded_by: Some(Uuid::from_u128(3)),
        included_optional: vec![Uuid::from_u128(7)],
        quantities: vec![QuantityChoice {
            line_id: Uuid::from_u128(7),
            quantity: "500".into(),
        }],
        totals: totals(),
    };
    assert_eq!(acceptance, expected);
    let mut portal = row();
    portal.2 = "portal".into();
    portal.4 = None;
    let portal = acceptance_of(portal).unwrap();
    assert_eq!(
        (portal.channel, portal.recorded_by),
        (AcceptanceChannel::Portal, None)
    );
}

#[test]
fn broken_rows_are_internal_errors() {
    let failure = |what: &str| AppError::Internal(format!("stored acceptance {what} is invalid"));
    let mut bad = row();
    bad.2 = "mail".into();
    assert_eq!(acceptance_of(bad), Err(failure("channel")));
    let mut bad = row();
    bad.5 = "{}".into();
    assert_eq!(acceptance_of(bad), Err(failure("included_optional")));
    let mut bad = row();
    bad.6 = "[1]".into();
    assert_eq!(acceptance_of(bad), Err(failure("quantities")));
    let mut bad = row();
    bad.7 = "[]".into();
    assert_eq!(acceptance_of(bad), Err(failure("totals")));
}

#[test]
fn values_are_written_as_json() {
    assert_eq!(
        json(&vec![Uuid::from_u128(1)]).unwrap(),
        json!([Uuid::from_u128(1)]).to_string()
    );
    assert_eq!(
        json(&totals()).unwrap(),
        serde_json::to_string(&totals()).unwrap()
    );
    let empty: Vec<QuantityChoice> = Vec::new();
    assert_eq!(json(&empty).unwrap(), "[]");
}
