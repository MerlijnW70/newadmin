use documents::{BuyerSnapshot, SellerSnapshot};

use crate::theme::Rgb;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaRow {
    pub label: Option<String>,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineRow {
    pub position: Option<String>,
    pub title: String,
    pub details: Vec<String>,
    pub quantity: String,
    pub unit_price: String,
    pub vat: String,
    pub amount: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TotalKind {
    Plain,
    Total,
    Note,
    Due,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TotalRow {
    pub label: String,
    pub amount: String,
    pub kind: TotalKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Terms {
    pub heading: String,
    pub rows: Vec<MetaRow>,
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Acceptance {
    pub heading: String,
    pub text: String,
    pub name: String,
    pub signature: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfModel {
    pub title: String,
    pub draft_mark: Option<String>,
    pub number: Option<String>,
    pub meta: Vec<MetaRow>,
    pub wordmark: String,
    pub sender: Vec<String>,
    pub return_line: Vec<String>,
    pub buyer_block: Vec<String>,
    pub buyer_vat: Option<String>,
    pub subject: Option<String>,
    pub intro: Option<String>,
    pub headers: [String; 6],
    pub lines: Vec<LineRow>,
    pub optional_heading: String,
    pub optional_lines: Vec<LineRow>,
    pub totals: Vec<TotalRow>,
    pub vat_notes: Vec<String>,
    pub terms: Terms,
    pub notes: Option<String>,
    pub acceptance: Option<Acceptance>,
    pub footer: Vec<String>,
    pub page_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parties {
    pub seller: SellerSnapshot,
    pub buyer: BuyerSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Logo {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Branding {
    pub accent: Option<Rgb>,
    pub logo: Option<Logo>,
}

impl Logo {
    pub fn usable(&self) -> bool {
        let pixels = u64::from(self.width) * u64::from(self.height);
        let bytes = u64::try_from(self.rgb.len()).ok();
        pixels > 0 && bytes == Some(pixels * 3)
    }
}

impl Branding {
    pub fn logo(&self) -> Option<&Logo> {
        self.logo.as_ref().filter(|logo| logo.usable())
    }
}
