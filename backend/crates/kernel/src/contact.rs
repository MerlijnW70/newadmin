pub const DEFAULT_COUNTRY: &str = "NL";
pub const MAX_PHONE_CHARS: usize = 40;
pub const MAX_POSTAL_CODE_CHARS: usize = 20;
pub const MAX_COC_CHARS: usize = 20;
pub const VAT_SEPARATORS: [char; 3] = [' ', '.', '-'];
const PHONE_SYMBOLS: [char; 6] = [' ', '+', '-', '(', ')', '.'];

fn digits(chars: &[char]) -> bool {
    chars.iter().all(char::is_ascii_digit)
}

fn without_spaces(value: &str) -> String {
    value.chars().filter(|c| *c != ' ').collect()
}

pub fn normalize_vat_number(value: &str) -> Option<String> {
    let value: String = value
        .to_uppercase()
        .chars()
        .filter(|c| !VAT_SEPARATORS.contains(c))
        .collect();
    let chars: Vec<char> = value.chars().collect();
    let general = (4..=15).contains(&chars.len())
        && chars
            .get(..2)
            .is_some_and(|prefix| prefix.iter().all(char::is_ascii_uppercase))
        && chars.get(2..).is_some_and(|rest| {
            rest.iter()
                .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
        });
    let dutch = !value.starts_with("NL")
        || (chars.len() == 14
            && chars.get(2..11).is_some_and(digits)
            && chars.get(11) == Some(&'B')
            && chars.get(12..).is_some_and(digits));
    (general && dutch).then_some(value)
}

pub fn normalize_coc_number(value: &str, dutch: bool) -> Option<String> {
    let value = without_spaces(value);
    let chars: Vec<char> = value.chars().collect();
    let valid = if dutch {
        chars.len() == 8 && digits(&chars)
    } else {
        chars.len() <= MAX_COC_CHARS && chars.iter().all(char::is_ascii_alphanumeric)
    };
    valid.then_some(value)
}

pub fn normalize_postal_code(value: &str, dutch: bool) -> Option<String> {
    if !dutch {
        return (value.chars().count() <= MAX_POSTAL_CODE_CHARS).then(|| value.to_string());
    }
    let chars: Vec<char> = without_spaces(value).to_uppercase().chars().collect();
    let valid = chars.len() == 6
        && chars.get(..4).is_some_and(digits)
        && chars
            .get(4..)
            .is_some_and(|letters| letters.iter().all(char::is_ascii_uppercase));
    valid.then(|| {
        let (number, letters) = chars.split_at(4);
        format!(
            "{} {}",
            number.iter().collect::<String>(),
            letters.iter().collect::<String>()
        )
    })
}

pub fn normalize_phone(value: &str) -> Option<String> {
    let allowed = value
        .chars()
        .all(|c| c.is_ascii_digit() || PHONE_SYMBOLS.contains(&c));
    (allowed && value.chars().count() <= MAX_PHONE_CHARS).then(|| value.to_string())
}

pub fn normalize_country(value: Option<&str>) -> Option<String> {
    let value = value.map_or(DEFAULT_COUNTRY.to_string(), str::to_uppercase);
    let valid = value.chars().count() == 2 && value.chars().all(|c| c.is_ascii_uppercase());
    valid.then_some(value)
}
