pub const XML_TYPE: &str = "application/xml";
pub const PDF_TYPE: &str = "application/pdf";
pub const PNG_TYPE: &str = "image/png";
pub const JPEG_TYPE: &str = "image/jpeg";

const PDF_MAGIC: &[u8] = b"%PDF-";
const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG_MAGIC: &[u8] = b"\xFF\xD8\xFF";
const BOM: &[u8] = b"\xEF\xBB\xBF";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Xml,
    Pdf,
    Png,
    Jpeg,
}

impl Kind {
    pub fn content_type(self) -> &'static str {
        match self {
            Kind::Xml => XML_TYPE,
            Kind::Pdf => PDF_TYPE,
            Kind::Png => PNG_TYPE,
            Kind::Jpeg => JPEG_TYPE,
        }
    }
}

fn is_xml(bytes: &[u8]) -> bool {
    let bytes = bytes.strip_prefix(BOM).unwrap_or(bytes);
    let start = bytes.iter().position(|byte| !byte.is_ascii_whitespace());
    let rest = start
        .and_then(|start| bytes.get(start..))
        .unwrap_or_default();
    rest.starts_with(b"<?xml") || matches!(rest, [b'<', next, ..] if next.is_ascii_alphabetic())
}

pub fn sniff(bytes: &[u8]) -> Option<Kind> {
    if bytes.starts_with(PDF_MAGIC) {
        Some(Kind::Pdf)
    } else if bytes.starts_with(PNG_MAGIC) {
        Some(Kind::Png)
    } else if bytes.starts_with(JPEG_MAGIC) {
        Some(Kind::Jpeg)
    } else if is_xml(bytes) {
        Some(Kind::Xml)
    } else {
        None
    }
}
