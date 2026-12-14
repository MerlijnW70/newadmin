#![cfg(test)]

use std::path::PathBuf;

use config::mail::{
    DEFAULT_PORT, DIR_VAR, FROM_VAR, HOST_VAR, MODE_VAR, PASSWORD_VAR, PORT_VAR, REDACTED, TLS_VAR,
    USERNAME_VAR, single_address,
};
use config::{ConfigError, MailSettings, SmtpCredentials, SmtpSettings, SmtpTls};

const FROM: &str = "billing@example.com";

fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let owned: Vec<(String, String)> = pairs
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    move |name: &str| {
        owned
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    }
}

fn parse(pairs: &[(&str, &str)]) -> Result<MailSettings, ConfigError> {
    MailSettings::from_lookup(&lookup(pairs))
}

fn refused(pairs: &[(&str, &str)]) -> (&'static str, String, String) {
    match parse(pairs) {
        Err(ConfigError::InvalidVar { var, value, reason }) => (var, value, reason),
        other => panic!("expected Err(ConfigError::InvalidVar), got {other:?}"),
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mail-config-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn smtp(extra: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
    let mut pairs = vec![
        (MODE_VAR, "smtp"),
        (FROM_VAR, FROM),
        (HOST_VAR, "smtp.example.com"),
    ];
    pairs.extend_from_slice(extra);
    pairs
}

fn smtp_settings(pairs: &[(&str, &str)]) -> SmtpSettings {
    match parse(pairs).unwrap() {
        MailSettings::Smtp(settings) => settings,
        other => panic!("expected MailSettings::Smtp, got {other:?}"),
    }
}

#[test]
fn r3_the_variables_have_their_names() {
    let names = [
        MODE_VAR,
        DIR_VAR,
        FROM_VAR,
        HOST_VAR,
        PORT_VAR,
        TLS_VAR,
        USERNAME_VAR,
        PASSWORD_VAR,
    ];
    let expected = [
        "APP_MAIL_MODE",
        "APP_MAIL_DIR",
        "APP_MAIL_FROM",
        "APP_SMTP_HOST",
        "APP_SMTP_PORT",
        "APP_SMTP_TLS",
        "APP_SMTP_USERNAME",
        "APP_SMTP_PASSWORD",
    ];
    assert_eq!(names, expected);
    assert_eq!((DEFAULT_PORT, REDACTED), (587, "***"));
}

#[test]
fn r3_disabled_is_the_default_and_needs_nothing() {
    assert_eq!(parse(&[]).unwrap(), MailSettings::Disabled);
    assert_eq!(MailSettings::default(), MailSettings::Disabled);
    let explicit = parse(&[(MODE_VAR, "disabled"), (FROM_VAR, "not an address")]);
    assert_eq!(explicit.unwrap(), MailSettings::Disabled);
    assert_eq!(MailSettings::Disabled.from_address(), None);
}

#[test]
fn r3_file_mode_needs_an_existing_directory_and_a_sender() {
    let dir = scratch("ok");
    let text = dir.to_str().unwrap();
    let settings = parse(&[(MODE_VAR, "file"), (DIR_VAR, text), (FROM_VAR, FROM)]).unwrap();
    let expected = MailSettings::File {
        dir: dir.clone(),
        from: FROM.into(),
    };
    assert_eq!(settings, expected);
    assert_eq!(settings.from_address(), Some(FROM));
    let (var, value, reason) = refused(&[(MODE_VAR, "file"), (FROM_VAR, FROM)]);
    assert_eq!((var, value.as_str()), (DIR_VAR, ""));
    assert_eq!(reason, "is required when APP_MAIL_MODE is file");
    let missing = dir.join("missing");
    let missing = missing.to_str().unwrap();
    let pairs = [(MODE_VAR, "file"), (DIR_VAR, missing), (FROM_VAR, FROM)];
    let (var, value, reason) = refused(&pairs);
    assert_eq!((var, value.as_str()), (DIR_VAR, missing));
    assert_eq!(reason, "must be an existing directory");
    let (var, _, reason) = refused(&[(MODE_VAR, "file"), (DIR_VAR, text)]);
    assert_eq!(var, FROM_VAR);
    assert_eq!(reason, "is required when APP_MAIL_MODE is file");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn r3_smtp_mode_has_defaults_for_port_and_tls() {
    let settings = smtp_settings(&smtp(&[]));
    let expected = SmtpSettings {
        from: FROM.into(),
        host: "smtp.example.com".into(),
        port: 587,
        tls: SmtpTls::StartTls,
        credentials: None,
    };
    assert_eq!(settings, expected);
    assert_eq!(SmtpTls::default(), SmtpTls::StartTls);
    let all = MailSettings::Smtp(settings);
    assert_eq!(all.from_address(), Some(FROM));
    let explicit = smtp_settings(&smtp(&[(PORT_VAR, "465"), (TLS_VAR, "tls")]));
    assert_eq!((explicit.port, explicit.tls), (465, SmtpTls::Tls));
    let starttls = smtp_settings(&smtp(&[(PORT_VAR, "1"), (TLS_VAR, "starttls")]));
    assert_eq!((starttls.port, starttls.tls), (1, SmtpTls::StartTls));
    assert_eq!(smtp_settings(&smtp(&[(PORT_VAR, "65535")])).port, 65535);
}

#[test]
fn r3_smtp_mode_rejects_what_it_cannot_use() {
    let (var, _, reason) = refused(&[(MODE_VAR, "smtp"), (FROM_VAR, FROM)]);
    assert_eq!(
        (var, reason.as_str()),
        (HOST_VAR, "is required when APP_MAIL_MODE is smtp")
    );
    let (var, _, _) = refused(&[(MODE_VAR, "smtp"), (FROM_VAR, FROM), (HOST_VAR, "  ")]);
    assert_eq!(var, HOST_VAR);
    let (var, _, reason) = refused(&[(MODE_VAR, "smtp"), (HOST_VAR, "smtp.example.com")]);
    assert_eq!(
        (var, reason.as_str()),
        (FROM_VAR, "is required when APP_MAIL_MODE is smtp")
    );
    for port in ["0", "65536", "-1", "x", ""] {
        let (var, value, reason) = refused(&smtp(&[(PORT_VAR, port)]));
        assert_eq!((var, value.as_str()), (PORT_VAR, port));
        assert_eq!(reason, "must be a whole number from 1 to 65535");
    }
    for tls in ["none", "plain", "TLS", ""] {
        let (var, value, reason) = refused(&smtp(&[(TLS_VAR, tls)]));
        assert_eq!(
            (var, value.as_str(), reason.as_str()),
            (TLS_VAR, tls, "must be starttls or tls")
        );
    }
    let (var, value, reason) = refused(&[(MODE_VAR, "pigeon")]);
    assert_eq!((var, value.as_str()), (MODE_VAR, "pigeon"));
    assert_eq!(reason, "must be disabled, file or smtp");
}

#[test]
fn r3_the_sender_is_exactly_one_address() {
    for good in [FROM, "a@b", "first.last+tag@example.com"] {
        assert!(single_address(good), "{good}");
        let settings = smtp_settings(&[
            (MODE_VAR, "smtp"),
            (FROM_VAR, good),
            (HOST_VAR, "smtp.example.com"),
        ]);
        assert_eq!(settings.from, good);
    }
    let bad = [
        "",
        "billing",
        "@example.com",
        "billing@",
        "a@b@example.com",
        "a@example.com, b@example.com",
        "a@example.com;b@example.com",
        "Billing <billing@example.com>",
        "a b@example.com",
        "billing@example.com\r\nBcc: x@example.com",
        "\"a\"@example.com",
        "a(b)@example.com",
        "a@[127.0.0.1]",
        "a\\b@example.com",
        "a\u{7}@example.com",
    ];
    for value in bad {
        assert!(!single_address(value), "{value:?}");
    }
    for value in &bad[1..] {
        let pairs = [
            (MODE_VAR, "smtp"),
            (FROM_VAR, *value),
            (HOST_VAR, "smtp.example.com"),
        ];
        let (var, shown, reason) = refused(&pairs);
        assert_eq!((var, shown.as_str()), (FROM_VAR, *value));
        assert_eq!(reason, "must be one email address");
    }
}

#[test]
fn r3_smtp_credentials_come_in_pairs() {
    let both = smtp(&[(USERNAME_VAR, "mailer"), (PASSWORD_VAR, "s3cret-value")]);
    let credentials = smtp_settings(&both).credentials.unwrap();
    assert_eq!(credentials.username(), "mailer");
    assert_eq!(credentials.password(), "s3cret-value");
    let blank = smtp(&[(USERNAME_VAR, " "), (PASSWORD_VAR, "")]);
    assert_eq!(smtp_settings(&blank).credentials, None);
    let reason = "APP_SMTP_USERNAME and APP_SMTP_PASSWORD must be set together";
    let only_user = smtp(&[(USERNAME_VAR, "mailer")]);
    let expected = (PASSWORD_VAR, "***".to_string(), reason.to_string());
    assert_eq!(refused(&only_user), expected);
    let only_password = smtp(&[(PASSWORD_VAR, "s3cret-value"), (USERNAME_VAR, " ")]);
    let expected = (USERNAME_VAR, "***".to_string(), reason.to_string());
    assert_eq!(refused(&only_password), expected);
    let error = parse(&only_password).unwrap_err().to_string();
    assert!(!error.contains("s3cret-value"), "{error}");
}

#[test]
fn r3_debug_output_redacts_the_credentials() {
    let credentials = SmtpCredentials::new("mailer-login".into(), "s3cret-value".into());
    assert_eq!(format!("{credentials:?}"), "SmtpCredentials(***)");
    let pairs = smtp(&[
        (USERNAME_VAR, "mailer-login"),
        (PASSWORD_VAR, "s3cret-value"),
    ]);
    let settings = parse(&pairs).unwrap();
    let debug = format!("{settings:?}");
    assert!(!debug.contains("s3cret-value"), "{debug}");
    assert!(!debug.contains("mailer-login"), "{debug}");
    assert!(debug.contains("SmtpCredentials(***)"), "{debug}");
    assert!(debug.contains("smtp.example.com"), "{debug}");
}

#[test]
fn r3_the_repository_env_example_documents_every_variable() {
    let text = include_str!("../../../../.env.example");
    for line in [
        "\nAPP_MAIL_MODE=disabled\n",
        "\nAPP_MAIL_DIR=\n",
        "\nAPP_MAIL_FROM=\n",
        "\nAPP_SMTP_HOST=\n",
        "\nAPP_SMTP_PORT=587\n",
        "\nAPP_SMTP_TLS=starttls\n",
        "\nAPP_SMTP_USERNAME=\n",
        "\nAPP_SMTP_PASSWORD=\n",
    ] {
        assert!(text.contains(line), "{line}");
    }
}
