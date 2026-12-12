use kernel::Locale;

use crate::token::Token;

const BROWSERS: [(&str, &str); 5] = [
    ("Edg/", "Edge"),
    ("OPR/", "Opera"),
    ("Firefox/", "Firefox"),
    ("Chrome/", "Chrome"),
    ("Safari/", "Safari"),
];

const SYSTEMS: [(&str, &str); 6] = [
    ("Windows", "Windows"),
    ("Android", "Android"),
    ("iPhone", "iOS"),
    ("iPad", "iOS"),
    ("Mac OS X", "macOS"),
    ("Linux", "Linux"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailText {
    pub subject: String,
    pub body: String,
}

pub fn verify_link(origin: &str, token: &Token) -> String {
    format!("{origin}/verify-email#token={}", token.encode())
}

pub fn reset_link(origin: &str, token: &Token) -> String {
    format!("{origin}/reset-password#token={}", token.encode())
}

pub fn login_link(origin: &str) -> String {
    format!("{origin}/login")
}

pub fn reset_request_link(origin: &str) -> String {
    format!("{origin}/reset-password")
}

fn first_match(user_agent: &str, table: &[(&str, &'static str)]) -> Option<&'static str> {
    table
        .iter()
        .find(|(marker, _)| user_agent.contains(marker))
        .map(|(_, name)| *name)
}

pub fn device_summary(locale: Locale, user_agent: Option<&str>) -> String {
    let agent = user_agent.unwrap_or_default();
    let unknown = match locale {
        Locale::Nl => "onbekend",
        Locale::En => "unknown",
    };
    let browser = first_match(agent, &BROWSERS).unwrap_or(unknown);
    let system = first_match(agent, &SYSTEMS).unwrap_or(unknown);
    match locale {
        Locale::Nl => format!("{browser} op {system}"),
        Locale::En => format!("{browser} on {system}"),
    }
}

pub fn verify_email(locale: Locale, link: &str) -> MailText {
    match locale {
        Locale::Nl => MailText {
            subject: "Bevestig je e-mailadres".into(),
            body: format!(
                "Welkom!\n\nBevestig je e-mailadres via deze link:\n\n{link}\n\n\
                 De link is 24 uur geldig en werkt één keer.\n\n\
                 Heb je geen account aangemaakt? Dan kun je deze e-mail negeren.\n"
            ),
        },
        Locale::En => MailText {
            subject: "Confirm your email address".into(),
            body: format!(
                "Welcome!\n\nConfirm your email address with this link:\n\n{link}\n\n\
                 The link is valid for 24 hours and works once.\n\n\
                 Did not create an account? Then you can ignore this email.\n"
            ),
        },
    }
}

pub fn password_reset(locale: Locale, link: &str) -> MailText {
    match locale {
        Locale::Nl => MailText {
            subject: "Wachtwoord opnieuw instellen".into(),
            body: format!(
                "Er is gevraagd om je wachtwoord opnieuw in te stellen.\n\n\
                 Kies een nieuw wachtwoord via deze link:\n\n{link}\n\n\
                 De link is 30 minuten geldig en werkt één keer. \
                 Daarna word je op al je apparaten afgemeld.\n\n\
                 Heb je dit niet gevraagd? Dan kun je deze e-mail negeren.\n"
            ),
        },
        Locale::En => MailText {
            subject: "Reset your password".into(),
            body: format!(
                "Someone asked to reset your password.\n\n\
                 Choose a new password with this link:\n\n{link}\n\n\
                 The link is valid for 30 minutes and works once. \
                 Afterwards you are signed out on all your devices.\n\n\
                 Did not ask for this? Then you can ignore this email.\n"
            ),
        },
    }
}

pub fn login_alert(locale: Locale, time: &str, device: &str) -> MailText {
    match locale {
        Locale::Nl => MailText {
            subject: "Nieuwe aanmelding op je account".into(),
            body: format!(
                "Er is aangemeld op je account vanaf een nieuw apparaat.\n\n\
                 Tijd: {time}\nApparaat: {device}\n\n\
                 Was jij dit niet? Wijzig dan meteen je wachtwoord \
                 en controleer je actieve sessies.\n"
            ),
        },
        Locale::En => MailText {
            subject: "New sign-in to your account".into(),
            body: format!(
                "Your account was signed in to from a new device.\n\n\
                 Time: {time}\nDevice: {device}\n\n\
                 Was this not you? Then change your password right away \
                 and review your active sessions.\n"
            ),
        },
    }
}

pub fn password_changed(locale: Locale, time: &str) -> MailText {
    match locale {
        Locale::Nl => MailText {
            subject: "Je wachtwoord is gewijzigd".into(),
            body: format!(
                "Je wachtwoord is opnieuw ingesteld via de e-maillink.\n\n\
                 Tijd: {time}\n\n\
                 Je bent op al je apparaten afgemeld. \
                 Was jij dit niet? Stel dan meteen een nieuw wachtwoord in \
                 en controleer je actieve sessies.\n"
            ),
        },
        Locale::En => MailText {
            subject: "Your password was changed".into(),
            body: format!(
                "Your password was reset through the email link.\n\n\
                 Time: {time}\n\n\
                 You were signed out on all your devices. \
                 Was this not you? Then reset your password right away \
                 and review your active sessions.\n"
            ),
        },
    }
}

pub fn signup_existing(locale: Locale, login: &str, reset: &str) -> MailText {
    match locale {
        Locale::Nl => MailText {
            subject: "Poging om een account aan te maken".into(),
            body: format!(
                "Iemand heeft geprobeerd een account aan te maken met dit e-mailadres.\n\n\
                 Er bestaat al een account voor dit adres, ook als het nog niet is bevestigd. \
                 Er is niets gewijzigd.\n\n\
                 Wil je aanmelden? Ga dan naar:\n\n{login}\n\n\
                 Weet je je wachtwoord niet meer? Stel het opnieuw in via:\n\n{reset}\n\n\
                 Was jij dit niet? Dan kun je deze e-mail negeren.\n"
            ),
        },
        Locale::En => MailText {
            subject: "Attempt to create an account".into(),
            body: format!(
                "Someone tried to create an account with this email address.\n\n\
                 An account for this address already exists, even if it is not confirmed yet. \
                 Nothing was changed.\n\n\
                 Want to sign in? Then go to:\n\n{login}\n\n\
                 Forgot your password? Reset it with:\n\n{reset}\n\n\
                 Was this not you? Then you can ignore this email.\n"
            ),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHROME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                          (KHTML, like Gecko) Chrome/131.0 Safari/537.36";
    const EDGE: &str = "Mozilla/5.0 (Windows NT 10.0) Chrome/131.0 Safari/537.36 Edg/131.0";
    const IPHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) \
                          AppleWebKit/605.1.15 Version/18.0 Mobile Safari/604.1";

    #[test]
    fn links_carry_the_token_in_the_fragment() {
        let token = Token::generate();
        let origin = "https://app.example.com";
        let verify = verify_link(origin, &token);
        assert_eq!(
            verify,
            format!(
                "https://app.example.com/verify-email#token={}",
                token.encode()
            )
        );
        let reset = reset_link(origin, &token);
        assert_eq!(
            reset,
            format!(
                "https://app.example.com/reset-password#token={}",
                token.encode()
            )
        );
    }

    #[test]
    fn devices_are_summarised_by_browser_and_system() {
        let cases = [
            (CHROME, "Chrome on Windows"),
            (EDGE, "Edge on Windows"),
            (IPHONE, "Safari on iOS"),
            (
                "Mozilla/5.0 (iPad; CPU OS 17_0) Safari/604.1",
                "Safari on iOS",
            ),
            (
                "Mozilla/5.0 (X11; Linux x86_64) Firefox/133.0",
                "Firefox on Linux",
            ),
            (
                "Mozilla/5.0 (Linux; Android 14) Chrome/131.0",
                "Chrome on Android",
            ),
            (
                "Mozilla/5.0 (Macintosh; Mac OS X 14_0) Chrome/131.0 OPR/115.0",
                "Opera on macOS",
            ),
            ("curl/8.0", "unknown on unknown"),
        ];
        for (agent, expected) in cases {
            assert_eq!(device_summary(Locale::En, Some(agent)), expected, "{agent}");
        }
        assert_eq!(device_summary(Locale::En, None), "unknown on unknown");
        assert_eq!(
            device_summary(Locale::Nl, Some(CHROME)),
            "Chrome op Windows"
        );
        assert_eq!(device_summary(Locale::Nl, None), "onbekend op onbekend");
    }

    #[test]
    fn verification_texts_hold_the_link_in_both_languages() {
        let nl = verify_email(Locale::Nl, "https://x.example.com/v");
        assert_eq!(nl.subject, "Bevestig je e-mailadres");
        assert!(
            nl.body.contains("\n\nhttps://x.example.com/v\n\n"),
            "{}",
            nl.body
        );
        assert!(nl.body.contains("24 uur geldig"));
        let en = verify_email(Locale::En, "https://x.example.com/v");
        assert_eq!(en.subject, "Confirm your email address");
        assert!(
            en.body.contains("\n\nhttps://x.example.com/v\n\n"),
            "{}",
            en.body
        );
        assert!(en.body.contains("valid for 24 hours"));
    }

    #[test]
    fn reset_texts_hold_the_link_in_both_languages() {
        let nl = password_reset(Locale::Nl, "https://x.example.com/r");
        assert_eq!(nl.subject, "Wachtwoord opnieuw instellen");
        assert!(nl.body.contains("\n\nhttps://x.example.com/r\n\n"));
        assert!(nl.body.contains("30 minuten geldig"));
        let en = password_reset(Locale::En, "https://x.example.com/r");
        assert_eq!(en.subject, "Reset your password");
        assert!(en.body.contains("\n\nhttps://x.example.com/r\n\n"));
        assert!(en.body.contains("valid for 30 minutes"));
    }

    #[test]
    fn alert_texts_hold_the_time_and_device_in_both_languages() {
        let nl = login_alert(Locale::Nl, "12-12-2026 14:05", "Chrome op Windows");
        assert_eq!(nl.subject, "Nieuwe aanmelding op je account");
        assert!(
            nl.body
                .contains("Tijd: 12-12-2026 14:05\nApparaat: Chrome op Windows\n")
        );
        assert!(nl.body.contains("Wijzig dan meteen je wachtwoord"));
        let en = login_alert(Locale::En, "12 Dec 2026, 14:05", "Chrome on Windows");
        assert_eq!(en.subject, "New sign-in to your account");
        assert!(
            en.body
                .contains("Time: 12 Dec 2026, 14:05\nDevice: Chrome on Windows\n")
        );
        assert!(en.body.contains("change your password right away"));
    }

    #[test]
    fn changed_texts_hold_the_time_in_both_languages() {
        let nl = password_changed(Locale::Nl, "12-12-2026 14:05");
        assert_eq!(nl.subject, "Je wachtwoord is gewijzigd");
        assert!(nl.body.contains("Tijd: 12-12-2026 14:05\n"));
        let en = password_changed(Locale::En, "12 Dec 2026, 14:05");
        assert_eq!(en.subject, "Your password was changed");
        assert!(en.body.contains("Time: 12 Dec 2026, 14:05\n"));
        assert!(en.body.contains("review your active sessions"));
    }
    #[test]
    fn signup_existing_texts_hold_both_links_and_no_token() {
        let origin = "https://app.example.com";
        assert_eq!(login_link(origin), "https://app.example.com/login");
        assert_eq!(
            reset_request_link(origin),
            "https://app.example.com/reset-password"
        );
        let login = login_link(origin);
        let reset = reset_request_link(origin);
        let nl = signup_existing(Locale::Nl, &login, &reset);
        assert_eq!(nl.subject, "Poging om een account aan te maken");
        assert!(
            nl.body
                .starts_with("Iemand heeft geprobeerd een account aan te maken")
        );
        assert!(nl.body.contains("ook als het nog niet is bevestigd"));
        assert!(nl.body.contains("Er is niets gewijzigd."));
        assert!(nl.body.contains("\n\nhttps://app.example.com/login\n\n"));
        assert!(
            nl.body
                .contains("\n\nhttps://app.example.com/reset-password\n\n")
        );
        assert!(nl.body.ends_with("Dan kun je deze e-mail negeren.\n"));
        let en = signup_existing(Locale::En, &login, &reset);
        assert_eq!(en.subject, "Attempt to create an account");
        assert!(
            en.body
                .starts_with("Someone tried to create an account with this email address.")
        );
        assert!(en.body.contains("even if it is not confirmed yet"));
        assert!(en.body.contains("Nothing was changed."));
        assert!(en.body.contains("\n\nhttps://app.example.com/login\n\n"));
        assert!(
            en.body
                .contains("\n\nhttps://app.example.com/reset-password\n\n")
        );
        assert!(en.body.ends_with("Then you can ignore this email.\n"));
        for body in [&nl.body, &en.body] {
            assert!(!body.contains("token"), "{body}");
        }
    }
}
