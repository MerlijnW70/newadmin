#![cfg(test)]

use documents::{
    BuyerSnapshot, Document, DocumentLine, DocumentTotals, LineTier, LineVat, RelatedDocument,
    SellerSnapshot, SnapshotAddress, Unit, VatBreakdown,
};
use einvoice::{UblFile, to_ubl};
use kernel::iban::normalize_iban;
use kernel::{AppError, Locale};
use uuid::Uuid;

const PLACEHOLDER: &str = "{{SELLER_IBAN}}";
const INVOICE_XML: &str = include_str!("fixtures/invoice.xml");
const CREDIT_NOTE_XML: &str = include_str!("fixtures/credit_note.xml");

fn seller_iban() -> String {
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

fn address(street: &str, postal_code: &str, city: &str) -> SnapshotAddress {
    SnapshotAddress {
        street: Some(street.into()),
        postal_code: Some(postal_code.into()),
        city: Some(city.into()),
        country_code: "NL".into(),
    }
}

fn seller() -> SellerSnapshot {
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

fn buyer() -> BuyerSnapshot {
    BuyerSnapshot {
        name: "Buyer Test BV".into(),
        kind: "company".into(),
        address: address("Klantweg 2", "5678 CD", "Klantstad"),
        vat_number: Some("NL987654321B01".into()),
        coc_number: Some("87654321".into()),
        email: Some("ap@buyer.test".into()),
    }
}

fn tier(from_quantity: &str, unit_price: &str) -> LineTier {
    LineTier {
        from_quantity: from_quantity.into(),
        unit_price: unit_price.into(),
    }
}

fn parts<const N: usize>(spec: &str) -> [String; N] {
    let parts: Vec<String> = spec.split('|').map(str::to_string).collect();
    parts.try_into().unwrap()
}

fn line(position: i32, spec: &str) -> DocumentLine {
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
        id: Uuid::from_u128(position as u128),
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
    }
}

fn group(spec: &str) -> VatBreakdown {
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

fn totals(spec: &str, breakdown: Vec<VatBreakdown>) -> DocumentTotals {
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

fn document(kind: &str, lines: Vec<DocumentLine>, totals: DocumentTotals) -> Document {
    Document {
        id: Uuid::from_u128(1),
        kind: kind.into(),
        status: "issued".into(),
        client_id: Uuid::from_u128(2),
        locale: Locale::Nl,
        currency: "EUR".into(),
        discount_basis_points: Some(500),
        notes: Some("Bedankt voor de opdracht".into()),
        buyer_reference: None,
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
        created_at: "2026-03-01T09:00:00.000000Z".into(),
        updated_at: "2026-03-02T09:00:00.000000Z".into(),
        version: 3,
    }
}

fn invoice() -> Document {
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
    let mut invoice = document("invoice", lines, totals);
    invoice.number = Some("F-2026-0042".into());
    invoice.due_date = Some("2026-04-01".into());
    invoice.buyer_reference = Some("PO-778".into());
    invoice
}

fn negate(text: &str) -> String {
    match text.strip_prefix('-') {
        Some(rest) => rest.to_string(),
        None if text.trim_start_matches(['0', '.']).is_empty() => text.to_string(),
        None => format!("-{text}"),
    }
}

fn credit_note() -> Document {
    let source = invoice();
    let mut note = source.clone();
    note.kind = "credit_note".into();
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
        kind: "invoice".into(),
        number: source.number,
        issue_date: source.issue_date,
        relation: "credits".into(),
    });
    note
}

type Edit = fn(&mut Document);

fn exported(document: &Document) -> UblFile {
    to_ubl(document).unwrap()
}

fn refused(document: &Document) -> AppError {
    to_ubl(document).unwrap_err()
}

#[test]
fn e1_the_golden_invoice_matches_exactly() {
    let file = exported(&invoice());
    let expected = INVOICE_XML.replace(PLACEHOLDER, &seller_iban());
    assert_eq!(file.xml, expected);
    assert_eq!(INVOICE_XML.matches(PLACEHOLDER).count(), 1);
    assert_eq!(file.file_name, "F-2026-0042.xml");
    assert!(!file.used_buyer_reference_fallback);
    assert!(!file.peppol_endpoint_missing);
    assert!(
        file.xml
            .contains("<cbc:BuyerReference>PO-778</cbc:BuyerReference>")
    );
}

#[test]
fn e1_an_optional_line_is_inconsistent() {
    let mut document = invoice();
    document.lines[2].optional = true;
    assert_eq!(refused(&document), einvoice::inconsistent("optional line"));
}

#[test]
fn e2_the_golden_credit_note_matches_exactly() {
    let file = exported(&credit_note());
    assert_eq!(file.xml, CREDIT_NOTE_XML);
    assert!(!CREDIT_NOTE_XML.contains("PaymentMeans"));
    assert_eq!(file.file_name, "C-2026-0007.xml");
    assert!(file.used_buyer_reference_fallback);
    assert!(
        file.xml
            .contains("<cbc:BuyerReference>C-2026-0007</cbc:BuyerReference>")
    );
}

#[test]
fn e3_documents_that_cannot_be_exported_are_refused() {
    let code = |document: &Document| refused(document).code();
    let mut draft = invoice();
    draft.status = "draft".into();
    assert_eq!(code(&draft), "not_exportable_status");
    let mut imported = invoice();
    imported.status = "imported".into();
    assert_eq!(code(&imported), "not_exportable_status");
    let mut quote = invoice();
    quote.kind = "quote".into();
    quote.status = "sent".into();
    assert_eq!(code(&quote), "not_exportable_kind");
    quote.status = "draft".into();
    assert_eq!(code(&quote), "not_exportable_kind");
    let mut draft_note = credit_note();
    draft_note.status = "draft".into();
    assert_eq!(code(&draft_note), "not_exportable_status");
    let mut no_iban = invoice();
    no_iban.seller.as_mut().unwrap().iban = None;
    assert_eq!(refused(&no_iban).status_code(), 409);
    assert_eq!(code(&no_iban), "seller_iban_missing");
    let mut no_identifier = invoice();
    let seller = no_identifier.seller.as_mut().unwrap();
    seller.coc_number = None;
    seller.vat_number = None;
    assert_eq!(code(&no_identifier), "seller_identifier_missing");
    let mut note = credit_note();
    note.seller.as_mut().unwrap().iban = None;
    assert_eq!(exported(&note).xml, CREDIT_NOTE_XML);
}

#[test]
fn e4_the_buyer_reference_falls_back_to_the_number() {
    let mut document = invoice();
    document.buyer_reference = None;
    let file = exported(&document);
    assert!(file.used_buyer_reference_fallback);
    let fallback = "<cbc:BuyerReference>F-2026-0042</cbc:BuyerReference>";
    assert!(file.xml.contains(fallback));
    document.buyer_reference = Some(String::new());
    assert!(exported(&document).used_buyer_reference_fallback);
}

fn party(xml: &str, wrapper: &str) -> String {
    let start = xml.find(&format!("<{wrapper}>")).unwrap();
    let end = xml.find(&format!("</{wrapper}>")).unwrap();
    xml[start..end].to_string()
}

#[test]
fn e5_a_consumer_has_no_endpoint_and_no_tax_scheme() {
    let mut document = invoice();
    let buyer = document.buyer.as_mut().unwrap();
    buyer.kind = "person".into();
    buyer.name = "Jan Test".into();
    buyer.coc_number = None;
    buyer.vat_number = None;
    buyer.email = None;
    let file = exported(&document);
    assert!(file.peppol_endpoint_missing);
    let customer = party(&file.xml, "cac:AccountingCustomerParty");
    assert!(!customer.contains("EndpointID"));
    assert!(!customer.contains("PartyTaxScheme"));
    assert!(!customer.contains("cac:Contact"));
    let legal = "<cac:PartyLegalEntity>\n        <cbc:RegistrationName>Jan Test</cbc:RegistrationName>\n      </cac:PartyLegalEntity>";
    assert!(customer.contains(legal), "{customer}");
    let buyer = document.buyer.as_mut().unwrap();
    buyer.vat_number = Some("NL987654321B01".into());
    let file = exported(&document);
    assert!(!file.peppol_endpoint_missing);
    let customer = party(&file.xml, "cac:AccountingCustomerParty");
    assert!(customer.contains("<cbc:EndpointID schemeID=\"9944\">NL987654321B01</cbc:EndpointID>"));
    assert!(!customer.contains("PartyTaxScheme"));
}

#[test]
fn e6_reverse_charge_has_a_zero_percent_exempt_subtotal() {
    let xml = exported(&invoice()).xml;
    let subtotal = "<cac:TaxSubtotal>
      <cbc:TaxableAmount currencyID=\"EUR\">285.00</cbc:TaxableAmount>
      <cbc:TaxAmount currencyID=\"EUR\">0.00</cbc:TaxAmount>
      <cac:TaxCategory>
        <cbc:ID>AE</cbc:ID>
        <cbc:Percent>0</cbc:Percent>
        <cbc:TaxExemptionReasonCode>VATEX-EU-AE</cbc:TaxExemptionReasonCode>";
    assert!(xml.contains(subtotal));
}

#[test]
fn descriptions_and_notes_are_escaped() {
    let mut document = invoice();
    document.lines[2].description = "Fish & <chips> \"x\"".into();
    document.notes = Some("A & B".into());
    let xml = exported(&document).xml;
    assert!(xml.contains("<cbc:Name>Fish &amp; &lt;chips&gt; &quot;x&quot;</cbc:Name>"));
    assert!(xml.contains("<cbc:Note>A &amp; B</cbc:Note>"));
}

#[test]
fn optional_parts_are_left_out_when_missing() {
    let mut document = invoice();
    document.due_date = None;
    document.notes = None;
    let seller = document.seller.as_mut().unwrap();
    seller.bic = None;
    seller.coc_number = None;
    seller.phone = None;
    seller.email = None;
    seller.address.street = None;
    let xml = exported(&document).xml;
    for gone in [
        "DueDate",
        "PaymentTerms",
        "FinancialInstitutionBranch",
        "cbc:Note",
    ] {
        assert!(!xml.contains(gone), "{gone}");
    }
    let supplier = party(&xml, "cac:AccountingSupplierParty");
    assert!(supplier.contains("<cbc:EndpointID schemeID=\"9944\">NL123456789B01</cbc:EndpointID>"));
    assert!(!supplier.contains("schemeID=\"0106\""));
    assert!(!supplier.contains("cac:Contact"));
    assert!(!supplier.contains("StreetName"));
    let seller = document.seller.as_mut().unwrap();
    seller.vat_number = None;
    seller.coc_number = Some("12345678".into());
    seller.email = Some("billing@seller.test".into());
    let xml = exported(&document).xml;
    let supplier = party(&xml, "cac:AccountingSupplierParty");
    assert!(!supplier.contains("PartyTaxScheme"));
    let contact =
        "<cac:Contact>\n        <cbc:ElectronicMail>billing@seller.test</cbc:ElectronicMail>";
    assert!(supplier.contains(contact), "{supplier}");
}

#[test]
fn payment_terms_follow_the_locale_and_the_days() {
    let mut document = invoice();
    document.locale = Locale::En;
    document.due_date = Some("2026-03-03".into());
    let xml = exported(&document).xml;
    assert!(xml.contains("<cbc:Note>Payment within 1 day</cbc:Note>"));
    assert!(xml.contains("<cbc:AllowanceChargeReason>Discount 5%</cbc:AllowanceChargeReason>"));
    document.due_date = Some("2026-13-03".into());
    assert_eq!(refused(&document), einvoice::inconsistent("date"));
    document.due_date = Some("2026-03-03".into());
    document.issue_date = Some("x".into());
    assert_eq!(refused(&document), einvoice::inconsistent("date"));
}

#[test]
fn a_credit_note_with_a_due_date_gets_payment_means() {
    let mut note = credit_note();
    note.due_date = Some("2026-03-23".into());
    let xml = exported(&note).xml;
    let means = "</cac:AccountingCustomerParty>
  <cac:PaymentMeans>
    <cbc:PaymentMeansCode>58</cbc:PaymentMeansCode>
    <cbc:PaymentDueDate>2026-03-23</cbc:PaymentDueDate>
  </cac:PaymentMeans>
  <cac:AllowanceCharge>";
    assert!(xml.contains(means), "{xml}");
    assert!(!xml.contains("<cbc:DueDate>"));
    assert!(!xml.contains("PaymentTerms"));
    let mut bare = credit_note();
    bare.related.as_mut().unwrap().issue_date = None;
    let xml = exported(&bare).xml;
    let reference = "<cac:InvoiceDocumentReference>\n      <cbc:ID>F-2026-0042</cbc:ID>\n    </cac:InvoiceDocumentReference>";
    assert!(xml.contains(reference), "{xml}");
}

#[test]
fn broken_documents_are_inconsistent() {
    let cases: [(&str, Edit); 10] = [
        ("number", |d| d.number = None),
        ("issue_date", |d| d.issue_date = None),
        ("seller", |d| d.seller = None),
        ("buyer", |d| d.buyer = None),
        ("BR-CO-15", |d| d.totals.payable = "1446.06".into()),
        ("BR-CO-13", |d| d.totals.tax_exclusive = "1249.26".into()),
        ("BR-CO-14", |d| d.totals.vat_total = "196.81".into()),
        ("line kind", |d| d.lines[0].kind = "text".into()),
        ("discount", |d| d.discount_basis_points = None),
        ("amount", |d| d.lines[0].net = "760".into()),
    ];
    for (detail, edit) in cases {
        let mut document = invoice();
        edit(&mut document);
        assert_eq!(
            refused(&document),
            einvoice::inconsistent(detail),
            "{detail}"
        );
    }
    let mut tampered = invoice();
    tampered.totals.breakdown[0].taxable = "285.01".into();
    assert_eq!(refused(&tampered), einvoice::inconsistent("BR-S-08"));
    let mut negative = invoice();
    negative.lines[2].effective_unit_price = "-25".into();
    assert_eq!(refused(&negative), einvoice::inconsistent("BR-27"));
    for edit in [
        |d: &mut Document| d.related = None,
        |d: &mut Document| d.related.as_mut().unwrap().number = None,
    ] {
        let mut note = credit_note();
        edit(&mut note);
        assert_eq!(refused(&note), einvoice::inconsistent("related"));
    }
}
