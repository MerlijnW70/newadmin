pub const COUNTRIES: [(&str, &str); 31] = [
    ("belgië", "BE"),
    ("bulgarije", "BG"),
    ("cyprus", "CY"),
    ("denemarken", "DK"),
    ("duitsland", "DE"),
    ("estland", "EE"),
    ("finland", "FI"),
    ("frankrijk", "FR"),
    ("griekenland", "GR"),
    ("hongarije", "HU"),
    ("ierland", "IE"),
    ("italië", "IT"),
    ("kroatië", "HR"),
    ("letland", "LV"),
    ("litouwen", "LT"),
    ("luxemburg", "LU"),
    ("malta", "MT"),
    ("nederland", "NL"),
    ("oostenrijk", "AT"),
    ("polen", "PL"),
    ("portugal", "PT"),
    ("roemenië", "RO"),
    ("slovenië", "SI"),
    ("slowakije", "SK"),
    ("spanje", "ES"),
    ("tsjechië", "CZ"),
    ("zweden", "SE"),
    ("verenigd koninkrijk", "GB"),
    ("zwitserland", "CH"),
    ("noorwegen", "NO"),
    ("verenigde staten", "US"),
];

pub fn country_code(name: &str) -> Option<&'static str> {
    let name = name.trim().to_lowercase();
    COUNTRIES
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, code)| *code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn e4_dutch_names_map_to_iso_codes_ignoring_case() {
        assert_eq!(country_code("Ierland"), Some("IE"));
        assert_eq!(country_code(" NEDERLAND "), Some("NL"));
        assert_eq!(country_code("België"), Some("BE"));
        assert_eq!(country_code("Verenigd Koninkrijk"), Some("GB"));
        assert_eq!(country_code("Atlantis"), None);
        assert_eq!(country_code(""), None);
        let names = "België BE, Bulgarije BG, Cyprus CY, Denemarken DK, Duitsland DE, Estland EE, \
             Finland FI, Frankrijk FR, Griekenland GR, Hongarije HU, Ierland IE, Italië IT, \
             Kroatië HR, Letland LV, Litouwen LT, Luxemburg LU, Malta MT, Nederland NL, \
             Oostenrijk AT, Polen PL, Portugal PT, Roemenië RO, Slovenië SI, Slowakije SK, \
             Spanje ES, Tsjechië CZ, Zweden SE, Verenigd Koninkrijk GB, Zwitserland CH, \
             Noorwegen NO, Verenigde Staten US";
        let pairs: Vec<(&str, &str)> = names
            .split(", ")
            .map(|pair| pair.rsplit_once(' ').unwrap())
            .collect();
        assert_eq!(pairs.len(), COUNTRIES.len());
        for (name, code) in pairs {
            assert_eq!(country_code(name), Some(code), "{name}");
        }
    }
}
