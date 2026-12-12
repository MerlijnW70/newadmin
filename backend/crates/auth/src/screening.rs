use std::sync::Arc;

use kernel::Code;
use kernel::{AppError, FieldError};

use crate::breach::BreachList;
use crate::codes::{PASSWORD_BREACHED, PASSWORD_CONTEXT, PASSWORD_PATTERN};
use crate::password::password_error;

pub const MIN_CONTEXT_CHARS: usize = 4;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PasswordContext {
    pub email: String,
    pub display_name: String,
    pub organization_names: Vec<String>,
}

#[derive(Debug, Default)]
pub struct PasswordPolicy {
    pub app_name: String,
    pub breached: Option<Arc<BreachList>>,
}

fn password_field(code: Code, message: &str) -> FieldError {
    FieldError {
        field: "password".into(),
        code,
        detail: None,
        message: message.into(),
    }
}

fn pieces(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|piece| !piece.is_empty())
}

pub fn is_simple_pattern(password: &str) -> bool {
    let chars: Vec<char> = password.to_lowercase().chars().collect();
    let Some(first) = chars.first() else {
        return false;
    };
    if chars.iter().all(|c| c == first) {
        return true;
    }
    if !chars.iter().all(char::is_ascii_alphanumeric) {
        return false;
    }
    let steps: Vec<i64> = chars
        .windows(2)
        .map(|pair| i64::from(u32::from(pair[1])) - i64::from(u32::from(pair[0])))
        .collect();
    steps.iter().all(|&step| step == 1) || steps.iter().all(|&step| step == -1)
}

pub fn context_words(app_name: &str, context: &PasswordContext) -> Vec<String> {
    let email = context.email.trim().to_lowercase();
    let local = email
        .rsplit_once('@')
        .map_or(email.as_str(), |(local, _)| local);
    let mut words = vec![local.to_string(), app_name.trim().to_lowercase()];
    words.extend(pieces(local).map(str::to_string));
    let names = std::iter::once(&context.display_name).chain(&context.organization_names);
    for name in names {
        words.extend(pieces(&name.to_lowercase()).map(str::to_string));
    }
    words.retain(|word| word.chars().count() >= MIN_CONTEXT_CHARS);
    words
}

pub fn contains_context(password: &str, words: &[String]) -> bool {
    let password = password.to_lowercase();
    words.iter().any(|word| password.contains(word.as_str()))
}

impl PasswordPolicy {
    pub fn new(app_name: impl Into<String>, breached: Option<Arc<BreachList>>) -> PasswordPolicy {
        PasswordPolicy {
            app_name: app_name.into(),
            breached,
        }
    }

    pub async fn is_breached(&self, password: &str) -> Result<bool, AppError> {
        let Some(list) = &self.breached else {
            return Ok(false);
        };
        let list = Arc::clone(list);
        let password = password.to_string();
        tokio::task::spawn_blocking(move || list.contains(&password))
            .await
            .map_err(|error| AppError::Internal(format!("blocking task: {error}")))?
    }

    pub async fn screen(
        &self,
        password: &str,
        context: &PasswordContext,
    ) -> Result<Option<FieldError>, AppError> {
        if let Some(error) = password_error(password) {
            return Ok(Some(error));
        }
        if is_simple_pattern(password) {
            return Ok(Some(password_field(
                PASSWORD_PATTERN,
                "Password must not be one repeated character or a simple sequence",
            )));
        }
        if contains_context(password, &context_words(&self.app_name, context)) {
            return Ok(Some(password_field(
                PASSWORD_CONTEXT,
                "Password must not contain your name, email, organization or the app name",
            )));
        }
        if self.is_breached(password).await? {
            return Ok(Some(password_field(
                PASSWORD_BREACHED,
                "Password appears in a known data breach",
            )));
        }
        Ok(None)
    }
}
