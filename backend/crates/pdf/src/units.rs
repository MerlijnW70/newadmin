use documents::Unit;
use kernel::Locale;

pub const UNITS: [(Unit, &str, &str); 15] = [
    (Unit::Piece, "stuk", "piece"),
    (Unit::Hour, "uur", "hour"),
    (Unit::Day, "dag", "day"),
    (Unit::Week, "week", "week"),
    (Unit::Month, "maand", "month"),
    (Unit::Year, "jaar", "year"),
    (Unit::Kilometre, "km", "km"),
    (Unit::Metre, "m", "m"),
    (Unit::SquareMetre, "m²", "m²"),
    (Unit::CubicMetre, "m³", "m³"),
    (Unit::Kilogram, "kg", "kg"),
    (Unit::Litre, "liter", "litre"),
    (Unit::LumpSum, "post", "lump sum"),
    (Unit::Sheet, "vel", "sheet"),
    (Unit::Set, "set", "set"),
];

pub fn unit_label(unit: Unit, locale: Locale) -> &'static str {
    let (_, nl, en) = match unit {
        Unit::Piece => UNITS[0],
        Unit::Hour => UNITS[1],
        Unit::Day => UNITS[2],
        Unit::Week => UNITS[3],
        Unit::Month => UNITS[4],
        Unit::Year => UNITS[5],
        Unit::Kilometre => UNITS[6],
        Unit::Metre => UNITS[7],
        Unit::SquareMetre => UNITS[8],
        Unit::CubicMetre => UNITS[9],
        Unit::Kilogram => UNITS[10],
        Unit::Litre => UNITS[11],
        Unit::LumpSum => UNITS[12],
        Unit::Sheet => UNITS[13],
        Unit::Set => UNITS[14],
    };
    match locale {
        Locale::Nl => nl,
        Locale::En => en,
    }
}
