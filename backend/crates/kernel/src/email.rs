pub const MAX_EMAIL_CHARS: usize = 254;

pub fn normalize_email(email: &str) -> Option<String> {
    let email = email.trim().to_lowercase();
    if email.chars().count() > MAX_EMAIL_CHARS {
        return None;
    }
    let (local, domain) = email.split_once('@')?;
    if local.is_empty() || domain.is_empty() || domain.contains('@') {
        return None;
    }
    Some(email)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emails_are_trimmed_lowercased_and_checked() {
        assert_eq!(MAX_EMAIL_CHARS, 254);
        assert_eq!(
            normalize_email(" Ann@Example.COM "),
            Some("ann@example.com".into())
        );
        for bad in ["", "ann", "@example.com", "ann@", "a@b@c", "  @  "] {
            assert_eq!(normalize_email(bad), None, "{bad}");
        }
        let longest = format!("{}@{}", "a".repeat(64), "b".repeat(254 - 65));
        assert_eq!(normalize_email(&longest), Some(longest.clone()));
        assert_eq!(normalize_email(&format!("{longest}c")), None);
        let wide = format!("é@{}", "é".repeat(252));
        assert_eq!(normalize_email(&wide), Some(wide.clone()));
    }
}
