use std::str::FromStr;

use documents::LineVat;
use importer::ImportLine;
use importer::batch::DEFAULT_UNIT;
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, RoundingStrategy};

pub const SEPARATOR: &str = " | ";
pub const PIECE: &str = "p.st.";
pub const INVALID_LINE: &str = "invalid_line";
pub const UNSUPPORTED_UNIT: &str = "unsupported_unit";
pub const INVALID_RATE: &str = "invalid_rate";
pub const REVERSE_CHARGE: &str = "verlegd";
pub const UNDERIVABLE_QUANTITY: &str = "underivable_quantity";
pub const LINE_MISMATCH: &str = "line_mismatch";
const MAX_QUANTITY_SCALE: u32 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineError {
    pub field: String,
    pub code: &'static str,
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn integer_part(text: &str) -> bool {
    let mut groups = text.split('.');
    let first = groups.next().unwrap_or_default();
    let grouped = text.contains('.');
    let first_fits = digits(first) && (!grouped || first.len() <= 3);
    first_fits && groups.all(|group| group.len() == 3 && digits(group))
}

fn sign(text: &str) -> (&str, &str) {
    match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text),
    }
}

pub fn dutch_amount(text: &str) -> Option<String> {
    let (outer, rest) = sign(text);
    let (inner, unsigned) = match rest.trim_start().strip_prefix('€') {
        Some(after) => {
            let (inner, number) = sign(after.trim_start());
            (inner, number.trim_start())
        }
        None => ("", rest),
    };
    let sign = [outer, inner].concat();
    if sign.len() > 1 {
        return None;
    }
    let (whole, fraction) = match unsigned.split_once(',') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (unsigned, None),
    };
    if !integer_part(whole) || fraction.is_some_and(|fraction| !digits(fraction)) {
        return None;
    }
    let whole = whole.replace('.', "");
    Some(match fraction {
        Some(fraction) => format!("{sign}{whole}.{fraction}"),
        None => format!("{sign}{whole}"),
    })
}

fn euro_amount(text: &str) -> Option<(String, Decimal)> {
    let amount = dutch_amount(text).filter(|_| text.contains('€'))?;
    let value = Decimal::from_str_exact(&amount).ok()?;
    Some((amount, value))
}

fn euro(segment: &str, suffix: &str) -> Option<Decimal> {
    euro_amount(segment.strip_suffix(suffix)?).map(|(_, value)| value)
}

fn split_price(segment: &str) -> Option<(&str, &str)> {
    let digit = segment.find(|c: char| c.is_ascii_digit())?;
    let (amount, number) = segment.split_at(digit);
    let (number, unit) = number.split_once(' ')?;
    Some((&segment[..amount.len() + number.len()], unit))
}

pub fn quantity(segment: &str) -> Option<&str> {
    let number = segment.strip_suffix('x')?;
    let unsigned = number.strip_prefix('-').unwrap_or(number);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, "0"));
    (digits(whole) && digits(fraction)).then_some(number)
}

pub fn vat_label(segment: &str) -> Option<Option<LineVat>> {
    let label = segment.strip_prefix("Btw: ")?;
    let vat = |category: &str, basis_points: u32| {
        Some(LineVat {
            category: category.into(),
            basis_points,
        })
    };
    if label.contains(REVERSE_CHARGE) {
        return Some(vat("AE", 0));
    }
    let percent = label
        .strip_suffix("%)")
        .and_then(|rest| rest.rsplit_once('('))
        .and_then(|(_, number)| Decimal::from_str(&number.replace(',', ".")).ok());
    let points = percent.and_then(|percent| (percent * Decimal::from(100)).to_u32());
    let exact = percent
        .zip(points)
        .is_some_and(|(percent, points)| Decimal::from(points) == percent * Decimal::from(100));
    Some(match points.filter(|_| exact) {
        Some(0) => vat("Z", 0),
        Some(points) => vat("S", points),
        None => None,
    })
}

fn derived_quantity(net: Decimal, price: Decimal) -> Option<Decimal> {
    if price.is_zero() && net.is_zero() {
        return Some(Decimal::ONE);
    }
    let steps = net.checked_mul(Decimal::from(10_i64.pow(MAX_QUANTITY_SCALE)))?;
    let exact = steps.checked_rem(price)?.is_zero();
    exact
        .then(|| net.checked_div(price))
        .flatten()
        .map(|q| q.normalize())
}

fn reconciles(quantity: &str, price: Decimal, net: Decimal) -> bool {
    Decimal::from_str_exact(quantity)
        .ok()
        .and_then(|quantity| quantity.checked_mul(price))
        .is_some_and(|total| {
            total.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero) == net
        })
}

fn line_error(index: usize, field: &str, code: &'static str) -> LineError {
    let field = if field.is_empty() {
        format!("lines[{index}]")
    } else {
        format!("lines[{index}].{field}")
    };
    LineError { field, code }
}

fn parse_line(index: usize, text: &str) -> Result<ImportLine, Vec<LineError>> {
    let invalid = || vec![line_error(index, "", INVALID_LINE)];
    let segments: Vec<&str> = text.split(SEPARATOR).collect();
    let split = segments.len().saturating_sub(4);
    let (head, tail) = segments.split_at(split);
    let (Some((first, rest)), [price, net, vat, gross]) = (head.split_first(), tail) else {
        return Err(invalid());
    };
    let priced = split_price(price);
    let unit_price = priced.and_then(|(amount, _)| euro_amount(amount));
    let net = euro(net, " excl. btw");
    let gross = euro(gross, " incl. btw");
    let vat = vat_label(vat);
    let (Some((unit_price, price)), Some((_, unit)), Some(net), Some(_), Some(vat)) =
        (unit_price, priced, net, gross, vat)
    else {
        return Err(invalid());
    };
    let (quantity, description) = match quantity(first) {
        Some(quantity) => (Some(quantity.to_string()), rest),
        None => (derived_quantity(net, price).map(|q| q.to_string()), head),
    };
    let mut errors = Vec::new();
    if unit != PIECE {
        errors.push(line_error(index, "unit", UNSUPPORTED_UNIT));
    }
    if vat.is_none() {
        errors.push(line_error(index, "vat", INVALID_RATE));
    }
    match &quantity {
        None => errors.push(line_error(index, "quantity", UNDERIVABLE_QUANTITY)),
        Some(quantity) if !reconciles(quantity, price, net) => {
            errors.push(line_error(index, "", LINE_MISMATCH))
        }
        Some(_) => {}
    }
    match (vat, quantity) {
        (Some(vat), Some(quantity)) if errors.is_empty() => Ok(ImportLine {
            description: description.join(SEPARATOR),
            quantity,
            unit: Some(DEFAULT_UNIT.into()),
            unit_price,
            vat,
        }),
        _ => Err(errors),
    }
}

pub fn parse_lines(cell: &str) -> Result<Vec<ImportLine>, Vec<LineError>> {
    let mut lines = Vec::new();
    let mut errors = Vec::new();
    let texts = cell.lines().map(str::trim).filter(|text| !text.is_empty());
    for (index, text) in texts.enumerate() {
        match parse_line(index, text) {
            Ok(line) => lines.push(line),
            Err(found) => errors.extend(found),
        }
    }
    if errors.is_empty() {
        Ok(lines)
    } else {
        Err(errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAIL: &str = "€ 1,00 p.st. | € 1,00 excl. btw | Btw: hoog (21%) | € 1,21 incl. btw";

    fn one(text: &str) -> ImportLine {
        parse_lines(text).unwrap().remove(0)
    }

    fn errors(text: &str) -> Vec<(String, &'static str)> {
        let found = parse_lines(text).unwrap_err();
        found.into_iter().map(|e| (e.field, e.code)).collect()
    }

    fn pair(field: &str, code: &'static str) -> (String, &'static str) {
        (field.into(), code)
    }

    fn rate(label: &str) -> Option<(String, u32)> {
        vat_label(label)?.map(|vat| (vat.category, vat.basis_points))
    }

    #[test]
    fn e1_a_normal_line_reads_from_the_right() {
        let line = one(
            "30.0x | Item | € 4,15 p.st. | € 124,50 excl. btw | Btw: hoog (21%) | € 150,65 incl. btw",
        );
        let expected = ImportLine {
            description: "Item".into(),
            quantity: "30.0".into(),
            unit: Some("piece".into()),
            unit_price: "4.15".into(),
            vat: LineVat {
                category: "S".into(),
                basis_points: 2100,
            },
        };
        assert_eq!(line, expected);
    }

    #[test]
    fn e1_a_line_without_quantity_has_quantity_one() {
        let line = one(
            "Herstelkorting | € -50,00 p.st. | € -50,00 excl. btw | Btw: hoog (21%) | € -60,50 incl. btw",
        );
        assert_eq!(line.quantity, "1");
        assert_eq!(line.description, "Herstelkorting");
        assert_eq!(line.unit_price, "-50.00");
    }

    #[test]
    fn e1_descriptions_may_be_empty_or_hold_separators() {
        let empty =
            one("1.0x | € 0,01 p.st. | € 0,01 excl. btw | Btw: hoog (21%) | € 0,01 incl. btw");
        assert_eq!(
            (empty.description.as_str(), empty.quantity.as_str()),
            ("", "1.0")
        );
        let joined = one(&format!("1.0x | A | B | C | {TAIL}"));
        assert_eq!(joined.description, "A | B | C");
        let unquantified = one(&format!("A | 2x | {TAIL}"));
        assert_eq!(
            (unquantified.description, unquantified.quantity),
            ("A | 2x".into(), "1".into())
        );
    }

    #[test]
    fn e2_vat_labels_map_to_categories() {
        assert_eq!(rate("Btw: verlegd (0%)"), Some(("AE".into(), 0)));
        assert_eq!(rate("Btw: verlegd"), Some(("AE".into(), 0)));
        assert_eq!(rate("Btw: laag (9%)"), Some(("S".into(), 900)));
        assert_eq!(rate("Btw: nul (0%)"), Some(("Z".into(), 0)));
        assert_eq!(rate("Btw: hoog (21%)"), Some(("S".into(), 2100)));
        assert_eq!(rate("Btw: eigen (5,5%)"), Some(("S".into(), 550)));
        assert_eq!(rate("Btw: eigen (12.25%)"), Some(("S".into(), 1225)));
        for bad in [
            "Btw: hoog",
            "Btw: hoog (21)",
            "Btw: x (-9%)",
            "Btw: x (0.001%)",
            "Btw: (a%)",
        ] {
            assert_eq!(vat_label(bad), Some(None), "{bad}");
        }
        assert_eq!(vat_label("BTW: hoog (21%)"), None);
        let line =
            "1x | A | € 1,00 p.st. | € 1,00 excl. btw | Btw: geen | € 1,00 incl. btw".to_string();
        assert_eq!(errors(&line), vec![pair("lines[0].vat", "invalid_rate")]);
        assert_eq!(REVERSE_CHARGE, "verlegd");
    }

    #[test]
    fn r3_only_pieces_are_supported() {
        let hours = "1x | A | € 1,00 uur | € 1,00 excl. btw | Btw: hoog (21%) | € 1,21 incl. btw";
        assert_eq!(
            errors(hours),
            vec![pair("lines[0].unit", "unsupported_unit")]
        );
        let both = "1x | A | € 1,00 uur | € 1,00 excl. btw | Btw: x | € 1,21 incl. btw";
        let expected = vec![
            pair("lines[0].unit", "unsupported_unit"),
            pair("lines[0].vat", "invalid_rate"),
        ];
        assert_eq!(errors(both), expected);
        assert_eq!(PIECE, "p.st.");
    }

    #[test]
    fn r3_malformed_lines_are_invalid() {
        let malformed = [
            TAIL.to_string(),
            "A | € 1,00 p.st. | € 1,00 excl. btw | Btw: hoog (21%)".into(),
            format!("A | {}", TAIL.replace("€ 1,00 p.st.", "€ 1,0x p.st.")),
            format!("A | {}", TAIL.replace("€ 1,00 p.st.", "€ 1,00")),
            format!("A | {}", TAIL.replace("€ 1,00 p.st.", "1,00 p.st.")),
            format!("A | {}", TAIL.replace("€ 1,00 excl.", "€ x excl.")),
            format!("A | {}", TAIL.replace(" excl. btw", " excl.")),
            format!("A | {}", TAIL.replace("€ 1,21 incl.", "€ 1;21 incl.")),
            format!("A | {}", TAIL.replace(" incl. btw", "")),
            format!("A | {}", TAIL.replace("Btw: ", "VAT: ")),
        ];
        for line in malformed {
            assert_eq!(
                errors(&line),
                vec![pair("lines[0]", "invalid_line")],
                "{line}"
            );
        }
        let text = format!("A | {TAIL}\r\n\n  \nB | €\n");
        assert_eq!(errors(&text), vec![pair("lines[1]", "invalid_line")]);
        let two = parse_lines(&format!("A | {TAIL}\r\n\nB | {TAIL}\n")).unwrap();
        let names: Vec<&str> = two.iter().map(|l| l.description.as_str()).collect();
        assert_eq!(names, ["A", "B"]);
        assert_eq!(parse_lines(""), Ok(Vec::new()));
        assert_eq!((SEPARATOR, INVALID_LINE), (" | ", "invalid_line"));
    }

    #[test]
    fn r3_amounts_use_dutch_notation() {
        let good = [
            ("1.234,56", "1234.56"),
            ("-50,00", "-50.00"),
            ("12", "12"),
            ("1.234", "1234"),
            ("12.345.678,9", "12345678.9"),
            ("0,0125", "0.0125"),
        ];
        for (text, expected) in good {
            assert_eq!(dutch_amount(text).as_deref(), Some(expected), "{text}");
        }
        let bad = [
            "",
            "-",
            ",50",
            "1,",
            "1,2,3",
            "12.34,5",
            "1234.567,00",
            "abc",
            "1.2a4",
            "--1",
        ];
        for text in bad {
            assert_eq!(dutch_amount(text), None, "{text}");
        }
    }

    #[test]
    fn r3_quantities_end_in_x() {
        for (text, expected) in [("30.0x", "30.0"), ("-2x", "-2"), ("0.25x", "0.25")] {
            assert_eq!(quantity(text), Some(expected));
        }
        for text in ["x", "1.x", "a1x", "1.2.3x", "30.0", "-x", ".5x", "1 x"] {
            assert_eq!(quantity(text), None, "{text}");
        }
    }

    fn priced(head: &str, price: &str, net: &str) -> String {
        format!("{head} | {price} p.st. | {net} excl. btw | Btw: hoog (21%) | € 1,00 incl. btw")
    }

    #[test]
    fn r1_the_minus_may_come_before_or_after_the_euro_sign() {
        let good = "-€ 166,00;€ -166,00;- € 166,00;€ - 166,00;€-166,00;-€166,00;-  €  166,00";
        for text in good.split(';') {
            assert_eq!(dutch_amount(text).as_deref(), Some("-166.00"), "{text}");
        }
        assert_eq!(dutch_amount("€ 1.234,56").as_deref(), Some("1234.56"));
        assert_eq!(dutch_amount("€1").as_deref(), Some("1"));
        for bad in "-€ -1;€;- 1,00;€ € 1;1 €;--€ 1;€ 1 ;€ --1".split(';') {
            assert_eq!(dutch_amount(bad), None, "{bad}");
        }
        let line = one(
            "1.0x | Return | -€ 166,00 p.st. | -€ 166,00 excl. btw | Btw: hoog (21%) | -€ 200,86 incl. btw",
        );
        assert_eq!(
            (line.quantity, line.unit_price),
            ("1.0".into(), "-166.00".into())
        );
        let inner = one(&priced("1x | A", "€ -2,50", "- € 2,50"));
        assert_eq!(inner.unit_price, "-2.50");
        let huge = priced("1x | A", &format!("€ {}", "9".repeat(30)), "€ 1,00");
        assert_eq!(errors(&huge), vec![pair("lines[0]", "invalid_line")]);
    }

    #[test]
    fn r2_a_missing_quantity_is_derived_exactly() {
        let derive = |head: &str, price: &str, net: &str| {
            let line = one(&priced(head, price, net));
            (line.description, line.quantity, line.unit_price)
        };
        let surcharge = derive("Repair surcharge", "-€ 50,00", "€ 50,00");
        assert_eq!(
            surcharge,
            ("Repair surcharge".into(), "-1".into(), "-50.00".into())
        );
        let hours = derive("Hours", "€ 10,00", "€ 25,00");
        assert_eq!(hours, ("Hours".into(), "2.5".into(), "10.00".into()));
        assert_eq!(derive("Free", "€ 0,00", "€ 0,00").1, "1");
        assert_eq!(derive("None", "€ 5,00", "€ 0,00").1, "0");
        assert_eq!(derive("Fine", "€ 100,00", "€ 0,01").1, "0.0001");
        assert_eq!(MAX_QUANTITY_SCALE, 4);
    }

    #[test]
    fn r2_inexact_or_zero_priced_quantities_are_underivable() {
        let underivable = vec![pair("lines[0].quantity", "underivable_quantity")];
        let huge = "€ 1.000.000.000.000.000.000.000.000.000";
        let cases = [
            ("€ 3,00", "€ 10,00"),
            ("€ 0,00", "€ 1,00"),
            ("€ 1.000", "€ 0,01"),
            ("€ 3", huge),
        ];
        for (price, net) in cases {
            let line = priced("Hours", price, net);
            assert_eq!(errors(&line), underivable, "{line}");
        }
        let both = "Hours | € 3,00 uur | € 10,00 excl. btw | Btw: hoog (21%) | € 1,00 incl. btw";
        let unit = pair("lines[0].unit", "unsupported_unit");
        assert_eq!(errors(both), vec![unit, underivable[0].clone()]);
    }

    #[test]
    fn r3_every_line_must_reconcile_with_its_net() {
        let mismatch = vec![pair("lines[0]", "line_mismatch")];
        assert_eq!(errors(&priced("2.0x | Item", "€ 3,00", "€ 7,00")), mismatch);
        assert_eq!(errors(&priced("Item", "€ 1,00", "€ 1,005")), mismatch);
        let huge = format!("{}x | Item", "9".repeat(30));
        assert_eq!(errors(&priced(&huge, "€ 1,00", "€ 1,00")), mismatch);
        assert_eq!(one(&priced("0.5x | I", "€ 0,01", "€ 0,01")).quantity, "0.5");
        assert_eq!(
            one(&priced("0.3333x | I", "€ 3,00", "€ 1,00")).quantity,
            "0.3333"
        );
        let both = priced("1x | Item", "€ 1,00", "€ 2,00").replace("hoog (21%)", "x");
        let rate = pair("lines[0].vat", "invalid_rate");
        assert_eq!(errors(&both), vec![rate, mismatch[0].clone()]);
        let codes = (UNDERIVABLE_QUANTITY, LINE_MISMATCH);
        assert_eq!(codes, ("underivable_quantity", "line_mismatch"));
    }
}
