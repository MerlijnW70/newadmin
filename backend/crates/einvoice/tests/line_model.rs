#![cfg(test)]

use documents::{Document, LinePeriod, TierMode};
use ubl_documents::{document, exported, group, line, negate, tier, totals};

#[path = "support/ubl_documents.rs"]
pub mod ubl_documents;

fn flyers() -> Document {
    let mut flyers = line(1, "item|sheet|Flyers|1000|135|S|2100|0.135|135.00");
    flyers.tier_mode = TierMode::Package;
    flyers.tiers = vec![tier("500", "95"), tier("1000", "135"), tier("2500", "195")];
    flyers.next_tier = Some(tier("2500", "195"));
    flyers.details = Some("Full colour, both sides".into());
    flyers.period = Some(LinePeriod {
        start: "2026-03-01".into(),
        end: Some("2026-03-31".into()),
        label: Some("Periode".into()),
    });
    let breakdown = vec![group("S|2100|135.00|0.00|135.00|28.35")];
    let totals = totals("135.00|0.00|135.00|28.35|163.35", breakdown);
    let mut invoice = document(documents::DocumentKind::Invoice, vec![flyers], totals);
    invoice.discount_basis_points = None;
    invoice.notes = None;
    invoice.number = Some("F-2026-0050".into());
    invoice.buyer_reference = Some("PO-900".into());
    invoice
}

const TAX: &str = "    <cac:Item>
      <cbc:Name>Flyers</cbc:Name>
      <cac:ClassifiedTaxCategory>
        <cbc:ID>S</cbc:ID>
        <cbc:Percent>21</cbc:Percent>
        <cac:TaxScheme>
          <cbc:ID>VAT</cbc:ID>
        </cac:TaxScheme>
      </cac:ClassifiedTaxCategory>
    </cac:Item>
    <cac:Price>
      <cbc:PriceAmount currencyID=\"EUR\">135</cbc:PriceAmount>
      <cbc:BaseQuantity unitCode=\"ST\">1000</cbc:BaseQuantity>
    </cac:Price>
";

#[test]
fn e7_a_package_line_with_details_and_a_period() {
    let xml = exported(&flyers()).xml;
    let expected = format!(
        "  <cac:InvoiceLine>
    <cbc:ID>1</cbc:ID>
    <cbc:Note>Full colour, both sides</cbc:Note>
    <cbc:InvoicedQuantity unitCode=\"ST\">1000</cbc:InvoicedQuantity>
    <cbc:LineExtensionAmount currencyID=\"EUR\">135.00</cbc:LineExtensionAmount>
    <cac:InvoicePeriod>
      <cbc:StartDate>2026-03-01</cbc:StartDate>
      <cbc:EndDate>2026-03-31</cbc:EndDate>
    </cac:InvoicePeriod>
{TAX}  </cac:InvoiceLine>
"
    );
    assert!(xml.contains(&expected), "{xml}");
    let sums = "<cbc:LineExtensionAmount currencyID=\"EUR\">135.00</cbc:LineExtensionAmount>
    <cbc:TaxExclusiveAmount currencyID=\"EUR\">135.00</cbc:TaxExclusiveAmount>";
    assert!(xml.contains(sums), "{xml}");
}

#[test]
fn e7_a_single_date_is_both_start_and_end() {
    let mut invoice = flyers();
    let line = &mut invoice.lines[0];
    line.details = None;
    line.period = Some(LinePeriod {
        start: "2026-03-05".into(),
        end: None,
        label: None,
    });
    let xml = exported(&invoice).xml;
    let period = "<cbc:LineExtensionAmount currencyID=\"EUR\">135.00</cbc:LineExtensionAmount>
    <cac:InvoicePeriod>
      <cbc:StartDate>2026-03-05</cbc:StartDate>
      <cbc:EndDate>2026-03-05</cbc:EndDate>
    </cac:InvoicePeriod>";
    assert!(xml.contains(period), "{xml}");
    assert!(!xml.contains("<cbc:Note>"));
}

#[test]
fn e7_a_plain_line_has_no_note_period_or_base_quantity() {
    let mut invoice = flyers();
    let line = &mut invoice.lines[0];
    line.tier_mode = TierMode::Unit;
    line.tiers = Vec::new();
    line.next_tier = None;
    line.details = None;
    line.period = None;
    line.unit_price = "0.2".into();
    let xml = exported(&invoice).xml;
    for gone in ["cbc:Note", "InvoicePeriod", "BaseQuantity"] {
        assert!(!xml.contains(gone), "{gone}");
    }
    assert!(xml.contains("<cbc:PriceAmount currencyID=\"EUR\">0.135</cbc:PriceAmount>"));
}

#[test]
fn e7_a_credited_package_line_keeps_a_positive_base_quantity() {
    let mut note = flyers();
    note.kind = documents::DocumentKind::CreditNote;
    note.number = Some("C-2026-0009".into());
    note.related = Some(documents::RelatedDocument {
        id: uuid::Uuid::from_u128(1),
        kind: documents::DocumentKind::Invoice,
        number: Some("F-2026-0050".into()),
        issue_date: Some("2026-03-02".into()),
        relation: documents::DocumentRelation::Credits,
    });
    let line = &mut note.lines[0];
    line.quantity = negate(&line.quantity);
    line.net = negate(&line.net);
    let totals = &mut note.totals;
    for amount in [
        &mut totals.lines_net,
        &mut totals.tax_exclusive,
        &mut totals.vat_total,
        &mut totals.payable,
    ] {
        *amount = negate(amount);
    }
    for row in &mut totals.breakdown {
        for amount in [&mut row.lines_net, &mut row.taxable, &mut row.tax] {
            *amount = negate(amount);
        }
    }
    let xml = exported(&note).xml;
    let quantity = "<cbc:CreditedQuantity unitCode=\"ST\">1000</cbc:CreditedQuantity>
    <cbc:LineExtensionAmount currencyID=\"EUR\">135.00</cbc:LineExtensionAmount>";
    assert!(xml.contains(quantity), "{xml}");
    assert!(xml.contains(TAX), "{xml}");
}
