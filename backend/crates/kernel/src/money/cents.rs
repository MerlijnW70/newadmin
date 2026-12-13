#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fraction {
    Exactly2,
    UpTo2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    Signed,
    Unsigned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cents;

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

impl Fraction {
    fn allows(self, fraction: Option<&str>) -> bool {
        match (self, fraction) {
            (Fraction::Exactly2, None) => false,
            (Fraction::UpTo2, None) => true,
            (Fraction::Exactly2, Some(text)) => text.len() == 2 && digits(text),
            (Fraction::UpTo2, Some(text)) => text.len() <= 2 && digits(text),
        }
    }
}

impl Cents {
    pub fn parse(text: &str, fraction: Fraction, sign: Sign) -> Option<i64> {
        let (negative, unsigned) = match (sign, text.strip_prefix('-')) {
            (Sign::Signed, Some(rest)) => (true, rest),
            (Sign::Unsigned, Some(_)) => return None,
            (_, None) => (false, text),
        };
        let (whole, part) = match unsigned.split_once('.') {
            Some((whole, part)) => (whole, Some(part)),
            None => (unsigned, None),
        };
        if !digits(whole) || !fraction.allows(part) {
            return None;
        }
        let whole: i64 = whole.parse().ok()?;
        let part: i64 = format!("{:0<2}", part.unwrap_or("0")).parse().ok()?;
        let value = whole.checked_mul(100)?.checked_add(part)?;
        Some(if negative { -value } else { value })
    }

    pub fn parse_max(text: &str, fraction: Fraction, sign: Sign, max: i64) -> Option<i64> {
        Cents::parse(text, fraction, sign).filter(|cents| cents.abs() <= max)
    }
}

#[cfg(test)]
#[path = "cents_tests.rs"]
mod tests;
