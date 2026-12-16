use documents::{
    BuyerSnapshot, Document, DocumentLine, DocumentTotals, LineTier, LineVat, RelatedDocument,
    SellerSnapshot, SnapshotAddress, TierMode, Unit, VatBreakdown,
};
use einvoice::{UblFile, to_ubl};
use kernel::iban::normalize_iban;
use kernel::{AppError, Locale};
use uuid::Uuid;

pub fn seller_iban() -> String {
    let bban = "ZZZZ0123456789";
    let digit = |c: char| c.to_digit(36).map(|value| value.to_string()).unwrap();
    let digits: String = format!("{bban}NL00").chars().map(digit).collect();
    let rest = digits
        .bytes()
        .fold(0, |rest, digit| (rest * 10 + u64::from(digit - b'0')) % 97);
    let iban = format!("NL{:02}{bban}", 98 - rest);
    assert_eq!(normalize_iban(&iban), Some(iban.clone()));
    iban
}

pub fn address(street: &str, postal_code: &str, city: &str) -> SnapshotAddress {
    SnapshotAddress {
        street: Some(street.into()),
        postal_code: Some(postal_code.into()),
        city: Some(city.into()),
        country_code: "NL".into(),
    }
}

pub fn seller() -> SellerSnapshot {
    SellerSnapshot {
        legal_name: "Seller Test BV".into(),
        address: address("Teststraat 1", "1234 AB", "Teststad"),
        vat_number: Some("NL123456789B01".into()),
        coc_number: Some("12345678".into()),
        iban: Some(seller_iban()),
        bic: Some("ZZZZNL2A".into()),
        email: Some("billing@seller.test".into()),
        phone: Some("+31 20 000 0000".into()),
        website: None,
    }
}

pub fn buyer() -> BuyerSnapshot {
    BuyerSnapshot {
        name: "Buyer Test BV".into(),
        kind: "company".into(),
        address: address("Klantweg 2", "5678 CD", "Klantstad"),
        vat_number: Some("NL987654321B01".into()),
        coc_number: Some("87654321".into()),
        email: Some("ap@buyer.test".into()),
    }
}

pub fn tier(from_quantity: &str, unit_price: &str) -> LineTier {
    LineTier {
        from_quantity: from_quantity.into(),
        unit_price: unit_price.into(),
    }
}

pub fn parts<const N: usize>(spec: &str) -> [String; N] {
    let parts: Vec<String> = spec.split('|').map(str::to_string).collect();
    parts.try_into().unwrap()
}

pub fn line(position: i32, spec: &str) -> DocumentLine {
    let [
        kind,
        unit,
        description,
        quantity,
        price,
        category,
        rate,
        effective,
        net,
    ] = parts(spec);
    DocumentLine {
        id: Uuid::from_u128(u128::try_from(position).unwrap()),
        position,
        description,
        quantity,
        unit: Unit::parse(&unit).unwrap(),
        unit_price: price,
        vat: LineVat {
            category,
            basis_points: rate.parse().unwrap(),
        },
        net,
        kind,
        optional: false,
        tiers: Vec::new(),
        effective_unit_price: effective,
        next_tier: None,
        details: None,
        period: None,
        tier_mode: TierMode::Unit,
    }
}

pub fn group(spec: &str) -> VatBreakdown {
    let [category, basis_points, lines_net, allowance, taxable, tax] = parts(spec);
    let basis_points = basis_points.parse().unwrap();
    VatBreakdown {
        category,
        basis_points,
        lines_net,
        allowance,
        taxable,
        tax,
    }
}

pub fn totals(spec: &str, breakdown: Vec<VatBreakdown>) -> DocumentTotals {
    let [
        lines_net,
        allowance_total,
        tax_exclusive,
        vat_total,
        payable,
    ] = parts(spec);
    DocumentTotals {
        lines_net,
        allowance_total,
        tax_exclusive,
        vat_total,
        payable,
        breakdown,
    }
}

pub fn document(
    kind: documents::DocumentKind,
    lines: Vec<DocumentLine>,
    totals: DocumentTotals,
) -> Document {
    Document {
        id: Uuid::from_u128(1),
        kind,
        status: documents::DocumentStatus::Issued,
        client_id: Uuid::from_u128(2),
        locale: Locale::Nl,
        currency: "EUR".into(),
        discount_basis_points: Some(500),
        notes: Some("Bedankt voor de opdracht".into()),
        buyer_reference: None,
        subject: None,
        intro: None,
        lines,
        totals,
        source_totals: None,
        optional_lines_net: "0.00".into(),
        number: None,
        issue_date: Some("2026-03-02".into()),
        due_date: None,
        valid_until: None,
        issued_at: Some("2026-03-02T09:00:00.000000Z".into()),
        seller: Some(seller()),
        buyer: Some(buyer()),
        related: None,
        credit_notes: Vec::new(),
        credited_total: None,
        open_total: None,
        converted_to: None,
        acceptance: None,
        created_at: "2026-03-01T09:00:00.000000Z".into(),
        updated_at: "2026-03-02T09:00:00.000000Z".into(),
        version: 3,
    }
}

pub fn invoice() -> Document {
    let mut lines = vec![
        line(1, "item|hour|Consultancy\nWorkshop|8|95|S|2100|95|760.00"),
        line(2, "item|piece|Stickers|250|1|S|2100|0.9|225.00"),
        line(3, "item|piece|Handboek|2|25|S|900|25|50.00"),
        line(4, "discount|lump_sum|Vaste klant|1|-20|S|2100|-20|-20.00"),
        line(5, "item|lump_sum|Installatie|1|300|AE|0|300|300.00"),
    ];
    lines[1].tiers = vec![tier("100", "0.9"), tier("1000", "0.75")];
    lines[1].next_tier = Some(tier("1000", "0.75"));
    let breakdown = vec![
        group("AE|0|300.00|15.00|285.00|0.00"),
        group("S|2100|965.00|48.25|916.75|192.52"),
        group("S|900|50.00|2.50|47.50|4.28"),
    ];
    let totals = totals("1315.00|65.75|1249.25|196.80|1446.05", breakdown);
    let mut invoice = document(documents::DocumentKind::Invoice, lines, totals);
    invoice.number = Some("F-2026-0042".into());
    invoice.due_date = Some("2026-04-01".into());
    invoice.buyer_reference = Some("PO-778".into());
    invoice
}

pub fn negate(text: &str) -> String {
    match text.strip_prefix('-') {
        Some(rest) => rest.to_string(),
        None if text.trim_start_matches(['0', '.']).is_empty() => text.to_string(),
        None => format!("-{text}"),
    }
}

pub fn credit_note() -> Document {
    let source = invoice();
    let mut note = source.clone();
    note.kind = documents::DocumentKind::CreditNote;
    note.id = Uuid::from_u128(9);
    note.number = Some("C-2026-0007".into());
    note.issue_date = Some("2026-03-09".into());
    note.due_date = None;
    note.buyer_reference = None;
    for line in &mut note.lines {
        line.quantity = negate(&line.quantity);
        line.net = negate(&line.net);
    }
    let totals = &mut note.totals;
    for amount in [
        &mut totals.lines_net,
        &mut totals.allowance_total,
        &mut totals.tax_exclusive,
        &mut totals.vat_total,
        &mut totals.payable,
    ] {
        *amount = negate(amount);
    }
    for row in &mut totals.breakdown {
        for amount in [
            &mut row.lines_net,
            &mut row.allowance,
            &mut row.taxable,
            &mut row.tax,
        ] {
            *amount = negate(amount);
        }
    }
    note.related = Some(RelatedDocument {
        id: source.id,
        kind: documents::DocumentKind::Invoice,
        number: source.number,
        issue_date: source.issue_date,
        relation: documents::DocumentRelation::Credits,
    });
    note
}

pub fn exported(document: &Document) -> UblFile {
    to_ubl(document).unwrap()
}

pub fn refused(document: &Document) -> AppError {
    to_ubl(document).unwrap_err()
}
