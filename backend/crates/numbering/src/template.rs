use kernel::Code;
use kernel::{AppError, AppResult, FieldError};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use kernel::date::{Date, MAX_YEAR, MIN_YEAR};

pub const MAX_TEMPLATE_CHARS: usize = 60;
pub const MAX_RENDERED_CHARS: usize = 40;
pub const INVALID_TEMPLATE: Code = Code::new("invalid_template");
pub const INVALID_RESET: Code = Code::new("invalid_reset");
pub const RESET_NEEDS_PERIOD_TOKEN: Code = Code::new("reset_needs_period_token");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Reset {
    Yearly,
    Monthly,
    Never,
}

impl Reset {
    pub fn as_str(&self) -> &'static str {
        match self {
            Reset::Yearly => "yearly",
            Reset::Monthly => "monthly",
            Reset::Never => "never",
        }
    }

    pub fn parse(text: &str) -> Option<Reset> {
        match text {
            "yearly" => Some(Reset::Yearly),
            "monthly" => Some(Reset::Monthly),
            "never" => Some(Reset::Never),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Literal(char),
    Year,
    ShortYear,
    Month,
    Seq(usize),
}

impl Part {
    fn width(&self) -> usize {
        match self {
            Part::Literal(_) => 1,
            Part::Year => 4,
            Part::ShortYear | Part::Month => 2,
            Part::Seq(digits) => *digits,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    parts: Vec<Part>,
}

fn token(name: &str) -> Option<Part> {
    match name {
        "YYYY" => Some(Part::Year),
        "YY" => Some(Part::ShortYear),
        "MM" => Some(Part::Month),
        _ => match name.strip_prefix("SEQ:")?.as_bytes() {
            [digit @ b'1'..=b'8'] => Some(Part::Seq(usize::from(digit - b'0'))),
            _ => None,
        },
    }
}

fn literal(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/' | '.')
}

impl Template {
    pub fn parse(text: &str) -> Option<Template> {
        if text.chars().count() > MAX_TEMPLATE_CHARS {
            return None;
        }
        let mut parts = Vec::new();
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            if c == '{' {
                let end = rest.find('}')?;
                parts.push(token(&rest[1..end])?);
                rest = &rest[end + 1..];
            } else if literal(c) {
                parts.push(Part::Literal(c));
                rest = &rest[1..];
            } else {
                return None;
            }
        }
        let seqs = parts.iter().filter(|p| matches!(p, Part::Seq(_))).count();
        let width: usize = parts.iter().map(Part::width).sum();
        (seqs == 1 && width <= MAX_RENDERED_CHARS).then_some(Template { parts })
    }

    fn has(&self, wanted: &[Part]) -> bool {
        self.parts.iter().any(|part| wanted.contains(part))
    }

    pub fn covers(&self, reset: Reset) -> bool {
        let year = self.has(&[Part::Year, Part::ShortYear]);
        match reset {
            Reset::Yearly => year,
            Reset::Monthly => year && self.has(&[Part::Month]),
            Reset::Never => true,
        }
    }
}

fn field_error(field: &str, code: Code, message: &str) -> FieldError {
    FieldError {
        field: field.into(),
        code,
        detail: None,
        message: message.into(),
    }
}

pub fn validate(template: &str, reset: &str) -> AppResult<(Template, Reset)> {
    let parsed = Template::parse(template);
    let period = Reset::parse(reset);
    let mut fields = Vec::new();
    if parsed.is_none() {
        fields.push(field_error(
            "template",
            INVALID_TEMPLATE,
            "Template must use letters, digits, - _ / . and the tokens {YYYY}, {YY}, {MM} and one {SEQ:1} to {SEQ:8}",
        ));
    }
    if period.is_none() {
        fields.push(field_error(
            "reset",
            INVALID_RESET,
            "Reset must be yearly, monthly or never",
        ));
    }
    match (parsed, period) {
        (Some(parsed), Some(period)) if parsed.covers(period) => Ok((parsed, period)),
        (Some(_), Some(_)) => Err(AppError::Validation {
            fields: vec![field_error(
                "reset",
                RESET_NEEDS_PERIOD_TOKEN,
                "The template needs the tokens of its reset period",
            )],
        }),
        _ => Err(AppError::Validation { fields }),
    }
}

pub fn render(template: &Template, date: Date, seq: i64) -> String {
    let (year, month) = (date.year(), date.month());
    template
        .parts
        .iter()
        .map(|part| match part {
            Part::Literal(c) => c.to_string(),
            Part::Year => format!("{year:04}"),
            Part::ShortYear => format!("{:02}", year % 100),
            Part::Month => format!("{month:02}"),
            Part::Seq(digits) => format!("{seq:0digits$}"),
        })
        .collect()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Period {
    pub year: Option<i32>,
    pub short_year: Option<i32>,
    pub month: Option<u32>,
}

fn number_field<T: std::str::FromStr>(text: &str) -> Option<T> {
    text.bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| text.parse().ok())
        .flatten()
}

fn read_part(part: Part, text: &str, period: &mut Period) -> Option<Option<i64>> {
    match part {
        Part::Literal(c) => (text.chars().eq([c])).then_some(None),
        Part::Year => {
            let year = number_field(text).filter(|y| (MIN_YEAR..=MAX_YEAR).contains(y))?;
            period.year = Some(year);
            Some(None)
        }
        Part::ShortYear => {
            period.short_year = Some(number_field(text)?);
            Some(None)
        }
        Part::Month => {
            let month = number_field(text).filter(|m| (1..=12).contains(m))?;
            period.month = Some(month);
            Some(None)
        }
        Part::Seq(digits) => {
            let padded = text.len() == digits || !text.starts_with('0');
            padded.then(|| number_field(text)).flatten().map(Some)
        }
    }
}

pub fn parse(template: &Template, number: &str) -> Option<(Period, i64)> {
    let fixed: usize = template
        .parts
        .iter()
        .filter(|part| !matches!(part, Part::Seq(_)))
        .map(Part::width)
        .sum();
    let seq_width = number.len().checked_sub(fixed)?;
    let mut period = Period::default();
    let mut seq = None;
    let mut rest = number;
    for part in &template.parts {
        let width = match part {
            Part::Seq(digits) if seq_width < *digits => return None,
            Part::Seq(_) => seq_width,
            other => other.width(),
        };
        let (text, tail) = (rest.get(..width)?, rest.get(width..)?);
        seq = read_part(*part, text, &mut period)?.or(seq);
        rest = tail;
    }
    let seq = seq?;
    let year = period
        .year
        .or(period.short_year.map(|short| MIN_YEAR + short));
    let date = Date::from_ymd(year.unwrap_or(MIN_YEAR), period.month.unwrap_or(1), 1)?;
    (render(template, date, seq) == number).then_some((period, seq))
}

pub fn period_key(reset: Reset, date: Date) -> String {
    let (year, month) = (date.year(), date.month());
    match reset {
        Reset::Yearly => format!("{year:04}"),
        Reset::Monthly => format!("{year:04}-{month:02}"),
        Reset::Never => "all".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(year: i32, month: u32, day: u32) -> Date {
        Date::from_ymd(year, month, day).unwrap()
    }

    fn code(template: &str, reset: &str) -> Vec<(String, Code)> {
        match validate(template, reset).unwrap_err() {
            AppError::Validation { fields } => {
                fields.into_iter().map(|f| (f.field, f.code)).collect()
            }
            _ => Vec::new(),
        }
    }

    fn one(field: &str, code: Code) -> Vec<(String, Code)> {
        vec![(field.to_string(), code)]
    }

    fn rendered(template: &str, date: Date, seq: i64) -> String {
        render(&Template::parse(template).unwrap(), date, seq)
    }

    #[test]
    fn resets_have_their_strings() {
        for (reset, text) in [
            (Reset::Yearly, "yearly"),
            (Reset::Monthly, "monthly"),
            (Reset::Never, "never"),
        ] {
            assert_eq!(reset.as_str(), text);
            assert_eq!(Reset::parse(text), Some(reset));
        }
        assert_eq!(Reset::parse("Yearly"), None);
        assert_eq!(Reset::parse(""), None);
    }

    #[test]
    fn e2_templates_render_the_examples() {
        assert_eq!(
            rendered("INV-{YYYY}{MM}-{SEQ:4}", day(2026, 12, 10), 42),
            "INV-202612-0042"
        );
        assert_eq!(
            rendered("NL-Q-{YY}-{SEQ:5}", day(2026, 12, 10), 42),
            "NL-Q-26-00042"
        );
        assert_eq!(rendered("{SEQ:2}", day(2026, 12, 10), 123), "123");
        assert_eq!(
            rendered("F-{YYYY}-{SEQ:4}", day(2026, 12, 10), 1),
            "F-2026-0001"
        );
        assert_eq!(
            rendered("a_b/c.{YY}{MM}{SEQ:1}", day(2003, 4, 1), 7),
            "a_b/c.03047"
        );
        assert_eq!(
            rendered("{SEQ:8}", day(2026, 12, 10), 12_345_678_901),
            "12345678901"
        );
    }

    #[test]
    fn e3_templates_without_their_period_tokens_are_refused() {
        let needs = one("reset", RESET_NEEDS_PERIOD_TOKEN);
        assert_eq!(code("F-{SEQ:4}", "yearly"), needs);
        assert_eq!(code("F-{YYYY}-{SEQ:4}", "monthly"), needs);
        assert_eq!(code("F-{MM}-{SEQ:4}", "monthly"), needs);
        assert_eq!(code("F-{MM}-{SEQ:4}", "yearly"), needs);
        let ok = |template: &str, reset: Reset| {
            let parsed = Template::parse(template).unwrap();
            assert_eq!(validate(template, reset.as_str()), Ok((parsed, reset)));
        };
        ok("F-{SEQ:4}", Reset::Never);
        ok("F-{YY}-{SEQ:4}", Reset::Yearly);
        ok("F-{YY}{MM}-{SEQ:4}", Reset::Monthly);
        ok("F-{YYYY}{MM}-{SEQ:4}", Reset::Monthly);
    }

    #[test]
    fn e3_malformed_templates_are_refused() {
        let invalid = one("template", INVALID_TEMPLATE);
        let cases = [
            ("F-{YYYY}", "yearly"),
            ("F-{SEQ:4}-{SEQ:4}", "never"),
            ("F {YYYY}-{SEQ:4}", "yearly"),
            ("{SEQ:9}", "never"),
            ("{SEQ:0}", "never"),
            ("{SEQ:08}", "never"),
            ("{SEQ:}", "never"),
            ("{SEQ4}", "never"),
            ("{seq:4}", "never"),
            ("{DD}{SEQ:4}", "never"),
            ("{YYYY{SEQ:4}", "never"),
            ("{SEQ:4", "never"),
            ("}{SEQ:4}", "never"),
            ("F#{SEQ:4}", "never"),
            ("\u{c9}{SEQ:4}", "never"),
            ("", "never"),
        ];
        for (template, reset) in cases {
            assert_eq!(code(template, reset), invalid, "{template}");
        }
        let both = vec![
            ("template".to_string(), INVALID_TEMPLATE),
            ("reset".to_string(), INVALID_RESET),
        ];
        assert_eq!(code("F-{YYYY}", "weekly"), both);
        assert_eq!(code("F-{SEQ:4}", "weekly"), one("reset", INVALID_RESET));
    }

    #[test]
    fn literals_are_letters_digits_and_four_marks() {
        for c in ['A', 'Z', 'a', 'z', '0', '9', '-', '_', '/', '.'] {
            assert!(literal(c), "{c}");
        }
        for c in [' ', '#', ',', ':', '{', '}', '\u{c9}', '+'] {
            assert!(!literal(c), "{c}");
        }
    }

    #[test]
    fn rendered_length_is_at_most_forty_characters() {
        let exactly = format!("{}{{SEQ:8}}", "A".repeat(32));
        assert!(Template::parse(&exactly).is_some());
        let over = format!("{}{{SEQ:8}}", "A".repeat(33));
        assert_eq!(Template::parse(&over), None);
        let tokens = format!("{}{{YYYY}}{{SEQ:4}}", "A".repeat(32));
        assert!(Template::parse(&tokens).is_some());
        let tokens = format!("{}{{YYYY}}{{SEQ:5}}", "A".repeat(32));
        assert_eq!(Template::parse(&tokens), None);
        let short = format!("{}{{YY}}{{MM}}{{SEQ:4}}", "A".repeat(32));
        assert!(Template::parse(&short).is_some());
        let short = format!("{}{{YY}}{{MM}}{{SEQ:4}}", "A".repeat(33));
        assert_eq!(Template::parse(&short), None);
    }

    #[test]
    fn templates_are_at_most_sixty_characters() {
        let sixty = format!("{}{{SEQ:1}}A", "{MM}".repeat(13));
        assert_eq!(sixty.chars().count(), 60);
        assert!(Template::parse(&sixty).is_some());
        let over = format!("{}{{SEQ:1}}A", "{MM}{YY}".repeat(7));
        assert_eq!(over.chars().count(), 64);
        assert_eq!(Template::parse(&over), None);
        let over = format!("{}{{YY}}{{SEQ:1}}", "{MM}".repeat(13));
        assert_eq!(over.chars().count(), 63);
        assert_eq!(Template::parse(&over), None);
        let over = format!("{}{{SEQ:1}}AB", "{MM}".repeat(13));
        assert_eq!(over.chars().count(), 61);
        assert_eq!(Template::parse(&over), None);
    }

    #[test]
    fn period_keys_follow_the_reset() {
        assert_eq!(period_key(Reset::Yearly, day(2026, 3, 1)), "2026");
        assert_eq!(period_key(Reset::Monthly, day(2026, 3, 1)), "2026-03");
        assert_eq!(period_key(Reset::Never, day(2026, 3, 1)), "all");
    }

    fn parsed(template: &str, number: &str) -> Option<(Period, i64)> {
        parse(&Template::parse(template).unwrap(), number)
    }

    fn period(year: Option<i32>, short_year: Option<i32>, month: Option<u32>) -> Period {
        Period {
            year,
            short_year,
            month,
        }
    }

    #[test]
    fn parse_is_the_inverse_of_render() {
        let yearly = period(Some(2026), None, None);
        assert_eq!(
            parsed("F-{YYYY}-{SEQ:4}", "F-2026-0042"),
            Some((yearly, 42))
        );
        assert_eq!(
            parsed("F-{YYYY}-{SEQ:4}", "F-2026-12345"),
            Some((yearly, 12_345))
        );
        assert_eq!(parsed("F-{YYYY}-{SEQ:4}", "F-2026-0000"), Some((yearly, 0)));
        let monthly = period(Some(2026), None, Some(12));
        assert_eq!(
            parsed("INV-{YYYY}{MM}-{SEQ:4}", "INV-202612-0042"),
            Some((monthly, 42))
        );
        let short = period(None, Some(3), Some(4));
        assert_eq!(
            parsed("a_b/c.{YY}{MM}{SEQ:1}", "a_b/c.03047"),
            Some((short, 7))
        );
        assert_eq!(parsed("{SEQ:2}", "123"), Some((Period::default(), 123)));
        assert_eq!(
            parsed("{SEQ:2}{YY}", "12326"),
            Some((period(None, Some(26), None), 123))
        );
        let both = period(Some(2026), Some(26), None);
        assert_eq!(parsed("{YYYY}-{YY}-{SEQ:1}", "2026-26-9"), Some((both, 9)));
        let seq = parsed("{SEQ:8}", "12345678901").map(|(_, seq)| seq);
        assert_eq!(seq, Some(12_345_678_901));
    }

    #[test]
    fn numbers_the_template_cannot_render_do_not_parse() {
        for (template, number) in [
            ("F-{YYYY}-{SEQ:4}", "2025-118"),
            ("F-{YYYY}-{SEQ:4}", "F-2026-042"),
            ("F-{YYYY}-{SEQ:4}", "F-2026-00042"),
            ("F-{YYYY}-{SEQ:4}", "G-2026-0042"),
            ("F-{YYYY}-{SEQ:4}", "F-1999-0042"),
            ("F-{YYYY}-{SEQ:4}", "F-3000-0042"),
            ("F-{YYYY}-{SEQ:4}", "F-20x6-0042"),
            ("F-{YYYY}-{SEQ:4}", "F-2026-00a2"),
            ("F-{YYYY}-{SEQ:4}", "F-2026-+042"),
            ("F-{YYYY}-{SEQ:4}", "F-2026_0042"),
            ("F-{YYYY}-{SEQ:4}", "F-é026-0042"),
            ("F-{YYYY}-{SEQ:4}", "F-2026-"),
            ("F-{YYYY}-{SEQ:4}", ""),
            ("{YYYY}{MM}-{SEQ:4}", "202613-0001"),
            ("{YYYY}{MM}-{SEQ:4}", "202600-0001"),
            ("{YYYY}-{YY}-{SEQ:1}", "2026-25-9"),
            ("{SEQ:2}", "99999999999999999999"),
        ] {
            assert_eq!(parsed(template, number), None, "{template} {number}");
        }
        assert_eq!(
            parsed("{YYYY}{MM}-{SEQ:4}", "200001-0001").map(|(p, _)| p.year),
            Some(Some(2000))
        );
        assert_eq!(
            parsed("{YYYY}{MM}-{SEQ:4}", "299901-0001").map(|(p, _)| p.year),
            Some(Some(2999))
        );
        assert_eq!(
            parsed("{MM}-{SEQ:1}", "01-1").map(|(p, _)| p.month),
            Some(Some(1))
        );
    }
}
