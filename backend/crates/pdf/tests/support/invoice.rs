use documents::{
    BuyerSnapshot, Document, DocumentLine, DocumentTotals, LineVat, SellerSnapshot,
    SnapshotAddress, TierMode, Unit, VatBreakdown,
};
use kernel::Locale;
use pdf::model::{MetaRow, TotalKind, TotalRow};
use pdf::{Parties, build};
use uuid::Uuid;

pub const IBAN: &str = "DE89370400440532013000";
pub const GROUPED: &str = "DE89 3704 0044 0532 0130 00";

pub fn address(street: &str) -> SnapshotAddress {
    SnapshotAddress {
        street: Some(street.into()),
        postal_code: Some("1234 AB".into()),
        city: Some("Teststad".into()),
        country_code: "NL".into(),
    }
}

pub fn parties(buyer: &str) -> Parties {
    Parties {
        seller: SellerSnapshot {
            legal_name: "Seller Test BV".into(),
            address: address("Teststraat 1"),
            vat_number: Some("NL000000000B01".into()),
            coc_number: Some("12345678".into()),
            iban: Some(IBAN.into()),
            bic: Some("ZZZZDEFF".into()),
            email: Some("info@seller.test".into()),
            phone: None,
            website: None,
        },
        buyer: BuyerSnapshot {
            name: buyer.into(),
            kind: "company".into(),
            address: address("Kopersweg 2"),
            vat_number: None,
            coc_number: None,
            email: None,
        },
    }
}

pub fn line(
    position: i32,
    description: &str,
    quantity: &str,
    price: &str,
    rate: u32,
) -> DocumentLine {
    let net = format!(
        "{:.2}",
        quantity.parse::<f64>().unwrap() * price.parse::<f64>().unwrap()
    );
    DocumentLine {
        id: Uuid::from_u128(u128::try_from(position).unwrap() + 100),
        position,
        description: description.into(),
        quantity: quantity.into(),
        unit: Unit::Hour,
        unit_price: price.into(),
        vat: LineVat {
            category: "S".into(),
            basis_points: rate,
        },
        net,
        kind: "item".into(),
        optional: false,
        tiers: Vec::new(),
        effective_unit_price: price.into(),
        next_tier: None,
        details: None,
        period: None,
        tier_mode: TierMode::Unit,
    }
}

pub fn group(rate: u32, taxable: &str, tax: &str) -> VatBreakdown {
    VatBreakdown {
        category: "S".into(),
        basis_points: rate,
        lines_net: taxable.into(),
        allowance: "0.00".into(),
        taxable: taxable.into(),
        tax: tax.into(),
    }
}

pub fn invoice(locale: Locale) -> Document {
    Document {
        id: Uuid::from_u128(0xabcdef12_0000_0000_0000_000000000001),
        kind: documents::DocumentKind::Invoice,
        status: documents::DocumentStatus::Issued,
        client_id: Uuid::from_u128(2),
        locale,
        currency: "EUR".into(),
        discount_basis_points: None,
        notes: None,
        buyer_reference: None,
        subject: None,
        intro: None,
        lines: vec![
            line(1, "Ontwerp werkzaamheden", "2", "300.00", 2100),
            line(2, "Advies", "3", "100.00", 2100),
            line(3, "Boeken", "1", "133.54", 900),
        ],
        totals: DocumentTotals {
            lines_net: "1033.54".into(),
            allowance_total: "0.00".into(),
            tax_exclusive: "1033.54".into(),
            vat_total: "201.02".into(),
            payable: "1234.56".into(),
            breakdown: vec![
                group(2100, "900.00", "189.00"),
                group(900, "133.54", "12.02"),
            ],
        },
        source_totals: None,
        optional_lines_net: "0.00".into(),
        number: Some("F-2026-0001".into()),
        issue_date: Some("2026-03-02".into()),
        due_date: Some("2026-04-01".into()),
        valid_until: None,
        issued_at: None,
        seller: None,
        buyer: None,
        related: None,
        credit_notes: Vec::new(),
        credited_total: None,
        open_total: Some("1234.56".into()),
        converted_to: None,
        acceptance: None,
        created_at: "c".into(),
        updated_at: "u".into(),
        version: 2,
    }
}

pub fn nl(document: &Document) -> pdf::PdfModel {
    build(document, &parties("Koper Test BV"), Locale::Nl).unwrap()
}

pub fn en(document: &Document) -> pdf::PdfModel {
    build(document, &parties("Buyer Test Ltd"), Locale::En).unwrap()
}

pub fn meta(label: Option<&str>, value: &str) -> MetaRow {
    MetaRow {
        label: label.map(String::from),
        value: value.into(),
    }
}

pub fn total(label: &str, amount: &str, kind: TotalKind) -> TotalRow {
    TotalRow {
        label: label.into(),
        amount: amount.into(),
        kind,
    }
}

pub fn plain(label: &str, amount: &str) -> TotalRow {
    total(label, amount, TotalKind::Plain)
}

pub fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

pub fn with_category(mut document: Document, categories: &[&str]) -> Document {
    for (line, category) in document.lines.iter_mut().zip(categories) {
        line.vat.category = category.to_string();
    }
    document
}

pub fn nl_error(document: &Document) -> &'static str {
    build(document, &parties("Koper Test BV"), Locale::Nl)
        .unwrap_err()
        .code()
        .as_str()
}
