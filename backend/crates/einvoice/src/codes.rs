use documents::Unit;
use kernel::Locale;

pub const OUTSIDE_SCOPE: &str = "O";

pub const TEXTS: [(&str, &str, &str); 3] = [
    (
        "einvoice.payment_terms",
        "Betaling binnen {days} dagen",
        "Payment within {days} days",
    ),
    (
        "einvoice.payment_terms_one_day",
        "Betaling binnen 1 dag",
        "Payment within 1 day",
    ),
    (
        "einvoice.discount",
        "Korting {percent}%",
        "Discount {percent}%",
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Text {
    PaymentTerms,
    PaymentTermsOneDay,
    Discount,
}

impl Text {
    fn entry(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Text::PaymentTerms => TEXTS[0],
            Text::PaymentTermsOneDay => TEXTS[1],
            Text::Discount => TEXTS[2],
        }
    }

    pub fn key(self) -> &'static str {
        self.entry().0
    }

    pub fn text(self, locale: Locale) -> &'static str {
        let (_, nl, en) = self.entry();
        match locale {
            Locale::Nl => nl,
            Locale::En => en,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category {
    pub code: String,
    pub basis_points: u32,
}

impl Category {
    pub fn percent(&self) -> Option<String> {
        (self.code != OUTSIDE_SCOPE).then(|| percent(self.basis_points, '.'))
    }

    pub fn exemption_reason(&self) -> Option<&'static str> {
        exemption_reason(&self.code)
    }
}

pub fn unit_code(unit: Unit) -> &'static str {
    match unit {
        Unit::Piece => "H87",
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

pub fn exemption_reason(category: &str) -> Option<&'static str> {
    match category {
        "AE" => Some("VATEX-EU-AE"),
        "K" => Some("VATEX-EU-IC"),
        "G" => Some("VATEX-EU-G"),
        "E" => Some("VATEX-EU-132"),
        OUTSIDE_SCOPE => Some("VATEX-EU-O"),
        _ => None,
    }
}

pub fn percent(basis_points: u32, separator: char) -> String {
    let whole = basis_points / 100;
    let rest = basis_points % 100;
    if rest == 0 {
        whole.to_string()
    } else if rest.is_multiple_of(10) {
        format!("{whole}{separator}{}", rest / 10)
    } else {
        format!("{whole}{separator}{rest:02}")
    }
}

pub fn payment_terms(locale: Locale, days: i64) -> String {
    if days == 1 {
        Text::PaymentTermsOneDay.text(locale).to_string()
    } else {
        let template = Text::PaymentTerms.text(locale);
        template.replace("{days}", &days.to_string())
    }
}

pub fn discount_reason(locale: Locale, basis_points: u32) -> String {
    let separator = match locale {
        Locale::Nl => ',',
        Locale::En => '.',
    };
    let shown = percent(basis_points, separator);
    Text::Discount.text(locale).replace("{percent}", &shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn category(code: &str, basis_points: u32) -> Category {
        Category {
            code: code.into(),
            basis_points,
        }
    }

    #[test]
    fn every_unit_has_its_recommendation_20_code() {
        let codes: Vec<&str> = Unit::ALL.into_iter().map(unit_code).collect();
        let expected = [
            "H87", "HUR", "DAY", "WEE", "MON", "ANN", "KMT", "MTR", "MTK", "MTQ", "KGM", "LTR",
            "LS", "ST", "SET",
        ];
        assert_eq!(codes, expected);
    }

    #[test]
    fn every_category_has_its_percent_and_exemption_reason() {
        let cases = [
            (category("S", 2100), Some("21"), None),
            (category("S", 900), Some("9"), None),
            (category("Z", 0), Some("0"), None),
            (category("AE", 0), Some("0"), Some("VATEX-EU-AE")),
            (category("K", 0), Some("0"), Some("VATEX-EU-IC")),
            (category("G", 0), Some("0"), Some("VATEX-EU-G")),
            (category("E", 0), Some("0"), Some("VATEX-EU-132")),
            (category("O", 0), None, Some("VATEX-EU-O")),
        ];
        for (category, percent, reason) in cases {
            assert_eq!(category.percent().as_deref(), percent, "{category:?}");
            assert_eq!(category.exemption_reason(), reason, "{category:?}");
        }
        assert_eq!(OUTSIDE_SCOPE, "O");
    }

    #[test]
    fn percentages_drop_trailing_zeros() {
        let cases = [
            (0, "0"),
            (500, "5"),
            (2100, "21"),
            (250, "2.5"),
            (1205, "12.05"),
            (1234, "12.34"),
            (10_000, "100"),
        ];
        for (basis_points, shown) in cases {
            assert_eq!(percent(basis_points, '.'), shown, "{basis_points}");
        }
        assert_eq!(percent(250, ','), "2,5");
    }

    #[test]
    fn texts_exist_in_dutch_and_english() {
        let keys: Vec<&str> = TEXTS.iter().map(|(key, _, _)| *key).collect();
        let expected = [
            "einvoice.payment_terms",
            "einvoice.payment_terms_one_day",
            "einvoice.discount",
        ];
        assert_eq!(keys, expected);
        let all = [Text::PaymentTerms, Text::PaymentTermsOneDay, Text::Discount];
        let found: Vec<&str> = all.into_iter().map(Text::key).collect();
        assert_eq!(found, expected);
        assert_eq!(payment_terms(Locale::Nl, 30), "Betaling binnen 30 dagen");
        assert_eq!(payment_terms(Locale::En, 30), "Payment within 30 days");
        assert_eq!(payment_terms(Locale::Nl, 1), "Betaling binnen 1 dag");
        assert_eq!(payment_terms(Locale::En, 1), "Payment within 1 day");
        assert_eq!(payment_terms(Locale::En, 0), "Payment within 0 days");
        assert_eq!(payment_terms(Locale::Nl, 2), "Betaling binnen 2 dagen");
        assert_eq!(discount_reason(Locale::Nl, 500), "Korting 5%");
        assert_eq!(discount_reason(Locale::En, 500), "Discount 5%");
        assert_eq!(discount_reason(Locale::Nl, 250), "Korting 2,5%");
        assert_eq!(discount_reason(Locale::En, 250), "Discount 2.5%");
    }
}
