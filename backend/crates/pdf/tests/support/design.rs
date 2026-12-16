use documents::{
    BuyerSnapshot, Document, DocumentKind, DocumentLine, DocumentStatus, DocumentTotals,
    LinePeriod, LineVat, SellerSnapshot, SnapshotAddress, TierMode, Unit, VatBreakdown,
};
use kernel::Locale;
use pdf::Parties;
use uuid::Uuid;

pub const TEST_IBAN: &str = "DE89370400440532013000";

fn address(street: &str, place: &str, city: &str) -> SnapshotAddress {
    SnapshotAddress {
        street: Some(street.into()),
        postal_code: Some(place.into()),
        city: Some(city.into()),
        country_code: "NL".into(),
    }
}

pub fn seller() -> SellerSnapshot {
    SellerSnapshot {
        legal_name: "Studio Noorderlicht BV".into(),
        address: address("Voorbeeldweg 1", "3511 AA", "Utrecht"),
        vat_number: Some("NL000099999B01".into()),
        coc_number: Some("87654321".into()),
        iban: Some(TEST_IBAN.into()),
        bic: Some("TESTDEFF".into()),
        email: Some("hallo@noorderlicht.example.com".into()),
        phone: Some("030 123 4567".into()),
        website: None,
    }
}

pub fn parties(buyer: &str, city: &str, vat: Option<&str>) -> Parties {
    Parties {
        seller: seller(),
        buyer: BuyerSnapshot {
            name: buyer.into(),
            kind: "company".into(),
            address: address("Voorbeeldstraat 12", "1234 AB", city),
            vat_number: vat.map(String::from),
            coc_number: None,
            email: Some("inkoop@example.com".into()),
        },
    }
}

pub struct Spec<'a> {
    pub title: &'a str,
    pub details: Option<&'a str>,
    pub quantity: &'a str,
    pub unit: Unit,
    pub price: &'a str,
    pub rate: u32,
    pub net: &'a str,
}

pub fn line(position: i32, spec: Spec) -> DocumentLine {
    let category = if spec.rate == 0 { "Z" } else { "S" };
    DocumentLine {
        id: Uuid::from_u128(u128::try_from(position).unwrap() + 100),
        position,
        description: spec.title.into(),
        quantity: spec.quantity.into(),
        unit: spec.unit,
        unit_price: spec.price.into(),
        vat: LineVat {
            category: category.into(),
            basis_points: spec.rate,
        },
        net: spec.net.into(),
        kind: "item".into(),
        optional: false,
        tiers: Vec::new(),
        effective_unit_price: spec.price.into(),
        next_tier: None,
        details: spec.details.map(String::from),
        period: None,
        tier_mode: TierMode::Unit,
    }
}

fn spec<'a>(
    title: &'a str,
    details: Option<&'a str>,
    (quantity, unit): (&'a str, Unit),
    price: &'a str,
    rate: u32,
    net: &'a str,
) -> Spec<'a> {
    Spec {
        title,
        details,
        quantity,
        unit,
        price,
        rate,
        net,
    }
}

pub fn group(category: &str, rate: u32, taxable: &str, tax: &str) -> VatBreakdown {
    VatBreakdown {
        category: category.into(),
        basis_points: rate,
        lines_net: taxable.into(),
        allowance: "0.00".into(),
        taxable: taxable.into(),
        tax: tax.into(),
    }
}

fn shared() -> [Spec<'static>; 3] {
    [
        spec(
            "Briefpapier A4, 90 gr",
            Some("Offset, enkelzijdig full colour (4/0), met digitale proefdruk."),
            ("1000", Unit::Sheet),
            "0.1350",
            2100,
            "135.00",
        ),
        spec(
            "Visitekaartjes 85 × 55 mm",
            Some("350 grams mat gesatineerd, dubbelzijdig full colour."),
            ("500", Unit::Piece),
            "0.19",
            2100,
            "95.00",
        ),
        spec(
            "Ontwerp huisstijl",
            Some("Logo in drie varianten, kleurenpalet en typografie, twee correctierondes."),
            ("12", Unit::Hour),
            "85.00",
            2100,
            "1020.00",
        ),
    ]
}

fn book() -> Spec<'static> {
    spec(
        "Jubileumboek, 64 pagina's gebonden",
        Some("Hardcover, 170 grams silk, full colour."),
        ("50", Unit::Piece),
        "18.50",
        900,
        "925.00",
    )
}

fn postage() -> Spec<'static> {
    spec(
        "Portokosten pakketverzending",
        None,
        ("1", Unit::Piece),
        "12.95",
        0,
        "12.95",
    )
}

fn banner() -> Spec<'static> {
    spec(
        "Roll-up banner 85 × 200 cm",
        Some("Inclusief draagtas."),
        ("2", Unit::Set),
        "79.00",
        2100,
        "158.00",
    )
}

fn document(kind: DocumentKind, lines: Vec<DocumentLine>, totals: DocumentTotals) -> Document {
    Document {
        id: Uuid::from_u128(0xabcdef12_0000_0000_0000_000000000005),
        kind,
        status: DocumentStatus::Sent,
        client_id: Uuid::from_u128(2),
        locale: Locale::Nl,
        currency: "EUR".into(),
        discount_basis_points: None,
        notes: None,
        buyer_reference: None,
        subject: None,
        intro: None,
        lines,
        totals,
        source_totals: None,
        optional_lines_net: "0.00".into(),
        number: None,
        issue_date: None,
        due_date: None,
        valid_until: None,
        issued_at: None,
        seller: None,
        buyer: None,
        related: None,
        credit_notes: Vec::new(),
        credited_total: None,
        open_total: None,
        converted_to: None,
        acceptance: None,
        created_at: "c".into(),
        updated_at: "u".into(),
        version: 1,
    }
}

fn numbered(specs: Vec<Spec>) -> Vec<DocumentLine> {
    let positions = 1..;
    positions
        .zip(specs)
        .map(|(at, spec)| line(at, spec))
        .collect()
}

pub fn quote() -> Document {
    let mut specs: Vec<Spec> = shared().into();
    specs.extend([book(), postage(), banner()]);
    let mut lines = numbered(specs);
    lines[5].optional = true;
    let totals = DocumentTotals {
        lines_net: "2187.95".into(),
        allowance_total: "0.00".into(),
        tax_exclusive: "2187.95".into(),
        vat_total: "345.75".into(),
        payable: "2533.70".into(),
        breakdown: vec![
            group("S", 2100, "1250.00", "262.50"),
            group("S", 900, "925.00", "83.25"),
            group("Z", 0, "12.95", "0.00"),
        ],
    };
    let mut quote = document(DocumentKind::Quote, lines, totals);
    quote.number = Some("OF-2026-0005".into());
    quote.issue_date = Some("2026-12-09".into());
    quote.valid_until = Some("2027-01-08".into());
    quote.buyer_reference = Some("Jubileum 2027".into());
    quote.subject = Some("Jubileumuitgave en drukwerk".into());
    quote.intro = Some("Beste Lotte, hierbij onze offerte voor het jubileumboek en het bijbehorende drukwerk. Wilt u een andere oplage? Neem dan contact met ons op.".into());
    quote.optional_lines_net = "158.00".into();
    quote
}

pub fn invoice() -> Document {
    let mut specs: Vec<Spec> = shared().into();
    specs.extend([
        spec(
            "Montage gevelreclame op locatie",
            None,
            ("1", Unit::Day),
            "640.00",
            2100,
            "640.00",
        ),
        spec(
            "Spandoek PVC, met zomen en ogen",
            None,
            ("3", Unit::SquareMetre),
            "32.50",
            2100,
            "97.50",
        ),
        banner(),
        book(),
        postage(),
        spec(
            "Spoedlevering binnen 48 uur",
            None,
            ("1", Unit::Piece),
            "75.00",
            2100,
            "75.00",
        ),
        spec(
            "Vaste-klantkorting",
            None,
            ("1", Unit::Piece),
            "-50.00",
            2100,
            "-50.00",
        ),
    ]);
    let mut lines = numbered(specs);
    lines[3].period = Some(LinePeriod {
        start: "2026-11-20".into(),
        end: None,
        label: Some("Uitgevoerd".into()),
    });
    let totals = DocumentTotals {
        lines_net: "3108.45".into(),
        allowance_total: "0.00".into(),
        tax_exclusive: "3108.45".into(),
        vat_total: "539.06".into(),
        payable: "3647.51".into(),
        breakdown: vec![
            group("S", 2100, "2170.50", "455.81"),
            group("S", 900, "925.00", "83.25"),
            group("Z", 0, "12.95", "0.00"),
        ],
    };
    let mut invoice = document(DocumentKind::Invoice, lines, totals);
    invoice.status = DocumentStatus::Issued;
    invoice.number = Some("F-2026-0012".into());
    invoice.issue_date = Some("2026-11-02".into());
    invoice.due_date = Some("2026-12-02".into());
    invoice.buyer_reference = Some("PO-8410".into());
    invoice.subject = Some("Huisstijl en drukwerk najaar 2026".into());
    invoice.intro = Some("Beste Femke, zoals afgesproken in ons overleg van 28 oktober: het ontwerp van de nieuwe huisstijl, het drukwerk en de montage van de gevelreclame.".into());
    invoice.open_total = Some("3163.51".into());
    invoice.credited_total = Some("0.00".into());
    invoice
}

pub fn quote_parties() -> Parties {
    parties("Proefstichting West", "Haarlem", None)
}

pub fn invoice_parties() -> Parties {
    parties("Testbedrijf Noord BV", "Groningen", Some("NL000099998B57"))
}
