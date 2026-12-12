use std::io::Write;

use auth::{ACCOUNT_NOT_FOUND, AdminReset};
use config::settings::DATABASE_URL_VAR;
use config::webauthn::PUBLIC_ORIGIN_VAR;
use db::Db;
use kernel::AppError;

pub const RESET_COMMAND: &str = "reset-password";
pub const RESET_USAGE: &str = "usage: server reset-password <email>";
pub const NO_ACCOUNT: &str = "no account for that address";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Usage,
    Issued(AdminReset),
    Failed(String),
}

impl Outcome {
    pub fn exit_code(&self) -> u8 {
        match self {
            Outcome::Issued(_) => 0,
            Outcome::Failed(_) => 1,
            Outcome::Usage => 2,
        }
    }

    pub fn write(&self, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
        let written = match self {
            Outcome::Issued(reset) => writeln!(out, "{}", report(reset)),
            Outcome::Failed(message) => writeln!(err, "{message}"),
            Outcome::Usage => writeln!(err, "{RESET_USAGE}"),
        };
        match written {
            Ok(()) => self.exit_code(),
            Err(_) => 1,
        }
    }
}

pub fn is_reset_command(first_arg: Option<&str>) -> bool {
    first_arg == Some(RESET_COMMAND)
}

pub fn email_argument(rest: &[String]) -> Option<&str> {
    match rest {
        [email] => Some(email.as_str()),
        _ => None,
    }
}

pub fn report(reset: &AdminReset) -> String {
    format!(
        "Reset link: {}\nExpires at: {} (UTC)",
        reset.link, reset.expires_at
    )
}

pub fn describe(error: &AppError) -> String {
    match error {
        AppError::BadRequest {
            code: ACCOUNT_NOT_FOUND,
            ..
        } => NO_ACCOUNT.to_string(),
        other => other.to_string(),
    }
}

async fn issue(email: &str) -> Result<AdminReset, String> {
    let (_, settings) = config::load().map_err(|error| error.to_string())?;
    let origin = settings
        .webauthn
        .as_ref()
        .map(|webauthn| webauthn.origin.clone())
        .ok_or_else(|| format!("{PUBLIC_ORIGIN_VAR} is not set"))?;
    let url = settings
        .database_url
        .as_ref()
        .ok_or_else(|| format!("{DATABASE_URL_VAR} is not set"))?;
    let db = Db::connect(url.expose(), 1)
        .await
        .map_err(|error| format!("cannot connect to database {url}: {error}"))?;
    auth::issue_admin_reset(&db, email, &origin)
        .await
        .map_err(|error| describe(&error))
}

pub async fn reset_password(rest: &[String]) -> u8 {
    let outcome = match email_argument(rest) {
        None => Outcome::Usage,
        Some(email) => match issue(email).await {
            Ok(reset) => Outcome::Issued(reset),
            Err(message) => Outcome::Failed(message),
        },
    };
    outcome.write(&mut std::io::stdout(), &mut std::io::stderr())
}

#[cfg(test)]
mod tests {
    use super::*;
    use auth::codes::TOKEN_INVALID;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    fn reset() -> AdminReset {
        AdminReset {
            link: "https://app.example.com/reset-password#token=abc".into(),
            expires_at: "2026-12-12T18:30:00Z".into(),
        }
    }

    fn written(outcome: &Outcome) -> (u8, String, String) {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = outcome.write(&mut out, &mut err);
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
        (code, text(out), text(err))
    }

    struct Broken;

    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("closed"))
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn r2_only_reset_password_selects_the_command() {
        assert!(is_reset_command(Some("reset-password")));
        for arg in [None, Some("reset"), Some("Reset-Password"), Some("")] {
            assert!(!is_reset_command(arg), "{arg:?}");
        }
    }

    #[test]
    fn r2_exactly_one_email_is_accepted() {
        let one = args(&["ann@example.com"]);
        assert_eq!(email_argument(&one), Some("ann@example.com"));
        assert_eq!(email_argument(&args(&[])), None);
        let two = args(&["ann@example.com", "extra"]);
        assert_eq!(email_argument(&two), None);
    }

    #[test]
    fn r2_an_issued_link_goes_to_stdout_with_exit_code_0() {
        let (code, out, err) = written(&Outcome::Issued(reset()));
        assert_eq!(code, 0);
        let expected = "Reset link: https://app.example.com/reset-password#token=abc\n\
                        Expires at: 2026-12-12T18:30:00Z (UTC)\n";
        assert_eq!(out, expected);
        assert_eq!(err, "");
    }

    #[test]
    fn r2_usage_goes_to_stderr_with_exit_code_2() {
        let (code, out, err) = written(&Outcome::Usage);
        assert_eq!(code, 2);
        assert_eq!(out, "");
        assert_eq!(err, "usage: server reset-password <email>\n");
    }

    #[test]
    fn r2_failures_go_to_stderr_with_exit_code_1() {
        let failed = Outcome::Failed(NO_ACCOUNT.into());
        let (code, out, err) = written(&failed);
        assert_eq!(code, 1);
        assert_eq!(out, "");
        assert_eq!(err, "no account for that address\n");
    }

    #[test]
    fn r2_a_failed_write_exits_with_1() {
        let issued = Outcome::Issued(reset());
        assert_eq!(issued.write(&mut Broken, &mut Vec::new()), 1);
        assert_eq!(Outcome::Usage.write(&mut Vec::new(), &mut Broken), 1);
    }

    #[test]
    fn r2_unknown_accounts_and_other_errors_are_described() {
        assert_eq!(describe(&auth::account_not_found()), NO_ACCOUNT);
        let other = AppError::BadRequest {
            code: TOKEN_INVALID,
            message: "bad".into(),
        };
        assert_eq!(describe(&other), "bad request: bad");
        assert_eq!(describe(&AppError::Unavailable), "service unavailable");
    }

    #[tokio::test]
    async fn r2_wrong_arguments_exit_with_2_without_a_database() {
        assert_eq!(reset_password(&args(&[])).await, 2);
        assert_eq!(reset_password(&args(&["a@example.com", "b"])).await, 2);
    }
}
