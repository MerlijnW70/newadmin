pub const MIN_LENGTH: usize = 15;
pub const MAX_LENGTH: usize = 34;
pub const GROUP_SIZE: usize = 4;
const MODULUS: u32 = 97;
const LENGTHS: [(&str, usize); 10] = [
    ("NL", 18),
    ("BE", 16),
    ("DE", 22),
    ("FR", 27),
    ("GB", 22),
    ("IE", 22),
    ("LU", 20),
    ("ES", 24),
    ("IT", 27),
    ("AT", 20),
];

fn length_fits(country: &str, length: usize) -> bool {
    match LENGTHS.iter().find(|(code, _)| *code == country) {
        Some((_, expected)) => length == *expected,
        None => (MIN_LENGTH..=MAX_LENGTH).contains(&length),
    }
}

fn remainder(values: impl Iterator<Item = u32>) -> u32 {
    values.fold(0, |rest, value| {
        let shift = if value < 10 { 10 } else { 100 };
        (rest * shift + value) % MODULUS
    })
}

pub fn normalize_iban(value: &str) -> Option<String> {
    let compact: String = value
        .chars()
        .filter(|c| *c != ' ')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let chars: Vec<char> = compact.chars().collect();
    if !length_fits(compact.get(..2)?, chars.len()) {
        return None;
    }
    let (head, tail) = chars.split_at_checked(4)?;
    let (country, check) = head.split_at_checked(2)?;
    let shaped = country.iter().all(char::is_ascii_uppercase)
        && check.iter().all(char::is_ascii_digit)
        && tail.iter().all(char::is_ascii_alphanumeric);
    let rearranged = tail.iter().chain(head);
    let values = rearranged.filter_map(|c| c.to_digit(36));
    (shaped && remainder(values) == 1).then_some(compact)
}

pub fn format_iban_display(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    let groups: Vec<String> = chars
        .chunks(GROUP_SIZE)
        .map(|group| group.iter().collect())
        .collect();
    groups.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numeric(text: &str) -> String {
        text.chars()
            .map(|c| match c {
                '0'..='9' => c.to_string(),
                _ => (u32::from(c) - u32::from('A') + 10).to_string(),
            })
            .collect()
    }

    fn mod97(digits: &str) -> u64 {
        let mut rest = String::new();
        for chunk in digits.as_bytes().chunks(7) {
            rest.push_str(std::str::from_utf8(chunk).unwrap());
            rest = (rest.parse::<u64>().unwrap() % 97).to_string();
        }
        rest.parse().unwrap()
    }

    fn build(country: &str, bban: &str) -> String {
        let check = 98 - mod97(&numeric(&format!("{bban}{country}00")));
        format!("{country}{check:02}{bban}")
    }

    fn bban(length: usize) -> String {
        let pattern = "ZZZZ0123456789XY";
        pattern.chars().cycle().take(length - 4).collect()
    }

    fn with_check(iban: &str, check: u64) -> String {
        format!(
            "{}{check:02}{}",
            iban.get(..2).unwrap(),
            iban.get(4..).unwrap()
        )
    }

    #[test]
    fn built_ibans_pass_and_keep_their_compact_form() {
        let nl = build("NL", "ZZZZ0000000001");
        assert_eq!(nl.len(), 18);
        assert_eq!(normalize_iban(&nl), Some(nl.clone()));
        let spaced = format_iban_display(&nl.to_lowercase());
        assert_eq!(normalize_iban(&spaced), Some(nl.clone()));
        assert_eq!(normalize_iban(&format!("  {nl} ")), Some(nl.clone()));
        for (country, bban) in [("NL", "ABCD9876543210"), ("BE", "ZZZ000000001")] {
            let iban = build(country, bban);
            assert_eq!(normalize_iban(&iban), Some(iban.clone()), "{country}");
        }
    }

    #[test]
    fn every_check_digit_but_the_right_one_is_rejected() {
        let nl = build("NL", "ZZZZ0000000001");
        let right: u64 = nl.get(2..4).unwrap().parse().unwrap();
        for check in 0..100 {
            let iban = with_check(&nl, check);
            assert_eq!(normalize_iban(&iban).is_some(), check == right, "{check}");
        }
        let letters = build("GB", "ZZZZ00000000000001");
        let swapped = letters.replacen("ZZZZ", "ZZZY", 1);
        assert_eq!(normalize_iban(&letters), Some(letters.clone()));
        assert_eq!(normalize_iban(&swapped), None);
        let digits = build("DE", "000000000000000001");
        let changed = digits.replacen("01", "10", 1);
        assert_eq!(normalize_iban(&digits), Some(digits.clone()));
        assert_eq!(normalize_iban(&changed), None);
    }

    #[test]
    fn table_countries_need_their_exact_length() {
        for (country, length) in LENGTHS {
            let iban = build(country, &bban(length));
            assert_eq!(normalize_iban(&iban), Some(iban.clone()), "{country}");
            for wrong in [length - 1, length + 1] {
                let iban = build(country, &bban(wrong));
                assert_eq!(normalize_iban(&iban), None, "{country} {wrong}");
            }
        }
        let expected = "NL18 BE16 DE22 FR27 GB22 IE22 LU20 ES24 IT27 AT20";
        let table: Vec<String> = LENGTHS.iter().map(|(c, l)| format!("{c}{l}")).collect();
        assert_eq!(table.join(" "), expected);
    }

    #[test]
    fn other_countries_need_fifteen_to_thirty_four_characters() {
        for length in [MIN_LENGTH, 16, 28, MAX_LENGTH] {
            let iban = build("XK", &bban(length));
            assert_eq!(normalize_iban(&iban), Some(iban.clone()), "{length}");
        }
        for length in [MIN_LENGTH - 1, MAX_LENGTH + 1] {
            assert_eq!(normalize_iban(&build("XK", &bban(length))), None);
        }
        assert_eq!((MIN_LENGTH, MAX_LENGTH), (15, 34));
    }

    #[test]
    fn illegal_shapes_are_rejected() {
        let nl = build("NL", "ZZZZ0000000001");
        let dollar = format!("{}${}", nl.get(..8).unwrap(), nl.get(9..).unwrap());
        let tab = format!("{}\t{}", nl.get(..8).unwrap(), nl.get(9..).unwrap());
        let accent = format!("{}é{}", nl.get(..8).unwrap(), nl.get(9..).unwrap());
        let short = nl.get(..17).unwrap();
        let long = format!("{nl}0");
        for bad in [dollar.as_str(), &tab, &accent, short, &long, "", "N", "NL"] {
            assert_eq!(normalize_iban(bad), None, "{bad}");
        }
        let digit_country = build("1L", &bban(18));
        let letter_check = format!("{}A{}", nl.get(..2).unwrap(), nl.get(3..).unwrap());
        assert_eq!(normalize_iban(&digit_country), None);
        assert_eq!(normalize_iban(&letter_check), None);
        let other = build("XK", &bban(16));
        let lower_check = format!("XKA{}", other.get(3..).unwrap());
        assert_eq!(normalize_iban(&lower_check), None);
    }

    #[test]
    fn display_groups_in_blocks_of_four() {
        let nl = build("NL", "ZZZZ0000000001");
        let display = format_iban_display(&nl);
        let expected = format!(
            "{} {} {} {} {}",
            nl.get(..4).unwrap(),
            nl.get(4..8).unwrap(),
            nl.get(8..12).unwrap(),
            nl.get(12..16).unwrap(),
            nl.get(16..).unwrap()
        );
        assert_eq!(display, expected);
        assert_eq!(format_iban_display(""), "");
        assert_eq!(format_iban_display("ABCD"), "ABCD");
        assert_eq!(format_iban_display("ABCDE"), "ABCD E");
        assert_eq!(GROUP_SIZE, 4);
    }
}
