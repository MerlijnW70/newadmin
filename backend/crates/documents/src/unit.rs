use kernel::AppError;
use kernel::Code;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub const INVALID_UNIT: Code = Code::new("invalid_unit");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Piece,
    Hour,
    Day,
    Week,
    Month,
    Year,
    Kilometre,
    Metre,
    SquareMetre,
    CubicMetre,
    Kilogram,
    Litre,
    LumpSum,
    Sheet,
    Set,
}

impl Unit {
    pub const ALL: [Unit; 15] = [
        Unit::Piece,
        Unit::Hour,
        Unit::Day,
        Unit::Week,
        Unit::Month,
        Unit::Year,
        Unit::Kilometre,
        Unit::Metre,
        Unit::SquareMetre,
        Unit::CubicMetre,
        Unit::Kilogram,
        Unit::Litre,
        Unit::LumpSum,
        Unit::Sheet,
        Unit::Set,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Unit::Piece => "piece",
            Unit::Hour => "hour",
            Unit::Day => "day",
            Unit::Week => "week",
            Unit::Month => "month",
            Unit::Year => "year",
            Unit::Kilometre => "kilometre",
            Unit::Metre => "metre",
            Unit::SquareMetre => "square_metre",
            Unit::CubicMetre => "cubic_metre",
            Unit::Kilogram => "kilogram",
            Unit::Litre => "litre",
            Unit::LumpSum => "lump_sum",
            Unit::Sheet => "sheet",
            Unit::Set => "set",
        }
    }

    pub fn uncefact_code(&self) -> &'static str {
        match self {
            Unit::Piece => "C62",
            Unit::Hour => "HUR",
            Unit::Day => "DAY",
            Unit::Week => "WEE",
            Unit::Month => "MON",
            Unit::Year => "ANN",
            Unit::Kilometre => "KMT",
            Unit::Metre => "MTR",
            Unit::SquareMetre => "MTK",
            Unit::CubicMetre => "MTQ",
            Unit::Kilogram => "KGM",
            Unit::Litre => "LTR",
            Unit::LumpSum => "LS",
            Unit::Sheet => "ST",
            Unit::Set => "SET",
        }
    }

    pub fn parse(value: &str) -> Option<Unit> {
        Unit::ALL.into_iter().find(|unit| unit.as_str() == value)
    }

    pub fn parse_field(value: &str, field: &str) -> Result<Unit, AppError> {
        Unit::parse(value)
            .ok_or_else(|| AppError::invalid(field, INVALID_UNIT, "Unit is not known"))
    }
}

impl TryFrom<String> for Unit {
    type Error = AppError;

    fn try_from(value: String) -> Result<Unit, AppError> {
        Unit::parse_field(&value, "unit")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kernel::FieldError;

    const TABLE: [(Unit, &str, &str); 15] = [
        (Unit::Piece, "piece", "C62"),
        (Unit::Hour, "hour", "HUR"),
        (Unit::Day, "day", "DAY"),
        (Unit::Week, "week", "WEE"),
        (Unit::Month, "month", "MON"),
        (Unit::Year, "year", "ANN"),
        (Unit::Kilometre, "kilometre", "KMT"),
        (Unit::Metre, "metre", "MTR"),
        (Unit::SquareMetre, "square_metre", "MTK"),
        (Unit::CubicMetre, "cubic_metre", "MTQ"),
        (Unit::Kilogram, "kilogram", "KGM"),
        (Unit::Litre, "litre", "LTR"),
        (Unit::LumpSum, "lump_sum", "LS"),
        (Unit::Sheet, "sheet", "ST"),
        (Unit::Set, "set", "SET"),
    ];

    fn invalid(field: &str) -> Result<Unit, AppError> {
        Err(AppError::Validation {
            fields: vec![FieldError {
                field: field.into(),
                code: INVALID_UNIT,
                detail: None,
                message: "Unit is not known".into(),
            }],
        })
    }

    #[test]
    fn every_unit_has_its_code_and_uncefact_code() {
        assert_eq!(Unit::ALL.to_vec(), TABLE.map(|(unit, _, _)| unit).to_vec());
        for (unit, code, uncefact) in TABLE {
            assert_eq!(unit.as_str(), code);
            assert_eq!(unit.uncefact_code(), uncefact);
            assert_eq!(Unit::parse(code), Some(unit));
            assert_eq!(Unit::parse_field(code, "f"), Ok(unit));
            assert_eq!(Unit::try_from(code.to_string()), Ok(unit));
            assert_eq!(serde_json::to_value(unit).unwrap(), code);
            let parsed: Unit = serde_json::from_value(serde_json::json!(code)).unwrap();
            assert_eq!(parsed, unit);
        }
    }

    #[test]
    fn unknown_units_are_invalid_unit() {
        for bad in ["bucket", "", "Piece", " hour", "C62", "lumpsum", "LUMP_SUM"] {
            assert_eq!(Unit::parse(bad), None, "{bad}");
            assert_eq!(Unit::parse_field(bad, "line.unit"), invalid("line.unit"));
            assert_eq!(Unit::try_from(bad.to_string()), invalid("unit"));
            assert!(serde_json::from_value::<Unit>(serde_json::json!(bad)).is_err());
        }
        assert_eq!(INVALID_UNIT, "invalid_unit");
    }

    #[test]
    fn unit_is_a_named_schema() {
        assert_eq!(<Unit as ToSchema>::name(), "Unit");
    }
}
