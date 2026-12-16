use documents::{BuyerSnapshot, SellerSnapshot};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaRow {
    pub label: Option<String>,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineRow {
    pub description: String,
    pub quantity: String,
    pub unit: String,
    pub unit_price: String,
    pub vat: String,
    pub amount: String,
    pub marker: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TotalRow {
    pub label: String,
    pub amount: String,
    pub strong: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfModel {
    pub title: String,
    pub draft_mark: Option<String>,
    pub number: Option<String>,
    pub meta: Vec<MetaRow>,
    pub seller_block: Vec<String>,
    pub buyer_block: Vec<String>,
    pub subject: Option<String>,
    pub intro: Option<String>,
    pub headers: [String; 6],
    pub lines: Vec<LineRow>,
    pub totals: Vec<TotalRow>,
    pub vat_notes: Vec<String>,
    pub payment: Option<String>,
    pub notes: Option<String>,
    pub footer: Vec<String>,
    pub page_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parties {
    pub seller: SellerSnapshot,
    pub buyer: BuyerSnapshot,
}
