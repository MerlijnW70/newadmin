pub mod bottom;
pub mod build;
pub mod format;
pub mod head;
pub mod labels;
pub mod layout;
pub mod model;
pub mod render;
pub mod rows;
pub mod sums;
pub mod table;
pub mod text;
pub mod theme;
pub mod units;

use documents::Document;
use documents::DocumentStatus;
use kernel::{AppResult, Locale};

pub use crate::build::build;
pub use crate::layout::layout;
pub use crate::model::{Branding, Logo, Parties, PdfModel};
pub use crate::render::render;
pub use crate::theme::PdfTheme;

pub const SHORT_ID: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfFile {
    pub bytes: Vec<u8>,
    pub file_name: String,
    pub text_substituted: bool,
}

pub fn safe_name(name: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    name.chars()
        .map(|c| if safe(c) { c } else { '_' })
        .collect()
}

pub fn file_name(document: &Document, locale: Locale) -> String {
    let number = document.number.as_deref();
    let name = match number.filter(|_| document.status != DocumentStatus::Draft) {
        Some(number) => number.to_string(),
        None => {
            let id = document.id.simple().to_string();
            let short: String = id.chars().take(SHORT_ID).collect();
            let prefix = match locale {
                Locale::Nl => "concept",
                Locale::En => "draft",
            };
            format!("{prefix}-{short}")
        }
    };
    format!("{}.pdf", safe_name(&name))
}

pub fn document_pdf(
    document: &Document,
    parties: &Parties,
    locale: Locale,
    theme: &PdfTheme,
    branding: &Branding,
) -> AppResult<PdfFile> {
    let model = build(document, parties, locale)?;
    let laid = layout(&model, theme, branding);
    Ok(PdfFile {
        bytes: render(&laid, theme),
        file_name: file_name(document, locale),
        text_substituted: laid.substituted,
    })
}
