use super::*;

#[test]
fn money_dates_quantities_and_percentages_follow_the_locale() {
    let amounts = [
        ("1234.56", "€ 1.234,56", "€1,234.56"),
        ("-1234.56", "-€ 1.234,56", "-€1,234.56"),
        ("0", "€ 0,00", "€0.00"),
        ("-0.001", "€ 0,00", "€0.00"),
        ("0.005", "€ 0,01", "€0.01"),
        ("999", "€ 999,00", "€999.00"),
        ("1000", "€ 1.000,00", "€1,000.00"),
        ("1234567.8", "€ 1.234.567,80", "€1,234,567.80"),
    ];
    for (amount, dutch, english) in amounts {
        assert_eq!(money(amount, Locale::Nl).unwrap(), dutch);
        assert_eq!(money(amount, Locale::En).unwrap(), english);
    }
    assert_eq!(money("x", Locale::Nl).unwrap_err().code(), "internal");
    assert_eq!(date("2026-03-02", Locale::Nl).unwrap(), "2 maart 2026");
    assert_eq!(date("2026-03-02", Locale::En).unwrap(), "2 March 2026");
    for (index, (dutch, english)) in MONTHS.iter().enumerate() {
        let iso = format!("2026-{:02}-31", index + 1);
        let shown = |locale| date(&iso, locale).unwrap();
        assert_eq!(shown(Locale::Nl), format!("31 {dutch} 2026"));
        assert_eq!(shown(Locale::En), format!("31 {english} 2026"));
    }
    for bad in [
        "2026-13-01",
        "2026-00-01",
        "2026-03-32",
        "2026-03-00",
        "x",
        "2026-03",
    ] {
        assert!(date(bad, Locale::Nl).is_err(), "{bad}");
    }
    let quantities = [
        ("2.000", "2", "2"),
        ("2.50", "2,5", "2.5"),
        ("-3", "-3", "-3"),
    ];
    for (value, dutch, english) in quantities {
        assert_eq!(quantity(value, Locale::Nl).unwrap(), dutch);
        assert_eq!(quantity(value, Locale::En).unwrap(), english);
    }
    assert!(quantity("two", Locale::Nl).is_err());
    let percents = [
        (2100, "21%", "21%"),
        (550, "5,5%", "5.5%"),
        (1205, "12,05%", "12.05%"),
    ];
    for (basis_points, dutch, english) in percents {
        assert_eq!(percent(basis_points, Locale::Nl), dutch);
        assert_eq!(percent(basis_points, Locale::En), english);
    }
    assert_eq!(percent(0, Locale::Nl), "0%");
}

#[test]
fn inconsistent_values_are_internal_errors() {
    assert_eq!(
        inconsistent("x"),
        AppError::Internal("format_inconsistent: x".into())
    );
    assert_eq!(decimal("x"), Err(inconsistent("x")));
    assert_eq!(
        decimal("1.50").map(|value| value.to_string()),
        Ok("1.50".into())
    );
    assert_eq!(money("x", Locale::En), Err(inconsistent("x")));
    assert_eq!(date("2026-03", Locale::En), Err(inconsistent("2026-03")));
    assert_eq!(
        date("2026-13-01", Locale::En),
        Err(inconsistent("2026-13-01"))
    );
    assert_eq!(quantity("two", Locale::En), Err(inconsistent("two")));
}

#[test]
fn large_amounts_are_grouped_by_thousands() {
    let value = Decimal::new(-123_456_789_012, 2);
    assert_eq!(money_value(value, Locale::Nl), "-€ 1.234.567.890,12");
    assert_eq!(money_value(value, Locale::En), "-€1,234,567,890.12");
    assert_eq!(
        money_value(Decimal::new(1_000_000, 2), Locale::En),
        "€10,000.00"
    );
    assert_eq!(
        money_value(Decimal::new(10_000_000, 2), Locale::En),
        "€100,000.00"
    );
    assert_eq!(money_value(Decimal::new(-5, 3), Locale::En), "-€0.01");
    assert_eq!(percent(1, Locale::En), "0.01%");
    assert_eq!(percent(10, Locale::Nl), "0,1%");
    assert_eq!(date("2026-1-5", Locale::En), Ok("5 January 2026".into()));
}
