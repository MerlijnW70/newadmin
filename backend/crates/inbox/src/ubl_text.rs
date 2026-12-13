use quick_xml::XmlVersion;
use quick_xml::events::{BytesRef, BytesStart};

pub fn has_doctype(xml: &str) -> bool {
    xml.as_bytes()
        .windows(9)
        .any(|window| window.eq_ignore_ascii_case(b"<!DOCTYPE"))
}

pub fn is_decimal(text: &str) -> bool {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, "0"));
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    digits(whole) && digits(fraction)
}

pub(crate) fn reference(general: &BytesRef<'_>) -> Option<String> {
    if general.is_char_ref() {
        let resolved = general.resolve_char_ref().ok().flatten();
        return resolved.map(String::from);
    }
    quick_xml::escape::resolve_predefined_entity(general).map(String::from)
}

pub(crate) fn attribute(start: &BytesStart<'_>, name: &str) -> Option<String> {
    let found = start.try_get_attribute(name).ok().flatten()?;
    let value = found.normalized_value(XmlVersion::Implicit1_0).ok()?;
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

pub(crate) fn first(slot: &mut Option<String>, value: Option<String>) {
    if slot.is_none() {
        *slot = value;
    }
}
