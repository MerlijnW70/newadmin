use auth::{DEVICE_TTL, Token};
use axum::http::HeaderMap;
use axum::http::header::COOKIE;
use config::Settings;

pub const MAX_AGE_SECS: u64 = 2_592_000;

pub fn session_name(settings: &Settings) -> &'static str {
    if settings.is_production() {
        "__Host-session"
    } else {
        "session"
    }
}

pub fn csrf_name(settings: &Settings) -> &'static str {
    if settings.is_production() {
        "__Host-csrf"
    } else {
        "csrf"
    }
}

fn build(name: &str, value: &str, http_only: bool, max_age: u64, secure: bool) -> String {
    with_same_site(name, value, http_only, "Lax", max_age, secure)
}

fn with_same_site(
    name: &str,
    value: &str,
    http_only: bool,
    same_site: &str,
    max_age: u64,
    secure: bool,
) -> String {
    let http_only = if http_only { "; HttpOnly" } else { "" };
    let secure = if secure { "; Secure" } else { "" };
    format!("{name}={value}{http_only}; SameSite={same_site}; Path=/; Max-Age={max_age}{secure}")
}

pub fn device_name(settings: &Settings) -> &'static str {
    if settings.is_production() {
        "__Host-device"
    } else {
        "device"
    }
}

pub fn device_cookie(settings: &Settings, value: &str) -> String {
    let max_age = DEVICE_TTL.as_secs();
    let secure = settings.is_production();
    with_same_site(
        device_name(settings),
        value,
        true,
        "Strict",
        max_age,
        secure,
    )
}

pub fn device_token(headers: &HeaderMap, settings: &Settings) -> Option<Token> {
    read_cookie(headers, device_name(settings)).and_then(Token::decode)
}

pub fn session_cookie(settings: &Settings, value: &str) -> String {
    build(
        session_name(settings),
        value,
        true,
        MAX_AGE_SECS,
        settings.is_production(),
    )
}

pub fn csrf_cookie(settings: &Settings, value: &str) -> String {
    build(
        csrf_name(settings),
        value,
        false,
        MAX_AGE_SECS,
        settings.is_production(),
    )
}

pub fn clear_session_cookie(settings: &Settings) -> String {
    build(
        session_name(settings),
        "",
        true,
        0,
        settings.is_production(),
    )
}

pub fn clear_csrf_cookie(settings: &Settings) -> String {
    build(csrf_name(settings), "", false, 0, settings.is_production())
}

pub fn read_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let header = headers.get(COOKIE)?.to_str().ok()?;
    header
        .split(';')
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value)
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn settings(env: &str) -> Settings {
        let env = env.to_string();
        Settings::from_lookup(&move |name: &str| (name == "APP_ENV").then(|| env.clone())).unwrap()
    }

    fn headers(values: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(COOKIE, HeaderValue::from_str(value).unwrap());
        }
        headers
    }

    #[test]
    fn development_cookies_are_not_secure() {
        let dev = settings("development");
        assert_eq!(
            session_cookie(&dev, "abc"),
            "session=abc; HttpOnly; SameSite=Lax; Path=/; Max-Age=2592000"
        );
        assert_eq!(
            csrf_cookie(&dev, "xyz"),
            "csrf=xyz; SameSite=Lax; Path=/; Max-Age=2592000"
        );
        assert_eq!(
            clear_session_cookie(&dev),
            "session=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0"
        );
        assert_eq!(
            clear_csrf_cookie(&dev),
            "csrf=; SameSite=Lax; Path=/; Max-Age=0"
        );
        assert_eq!(
            session_cookie(&settings("test"), "a"),
            session_cookie(&dev, "a")
        );
    }

    #[test]
    fn production_cookies_use_host_prefix_and_secure() {
        let prod = settings("production");
        assert_eq!(
            session_cookie(&prod, "abc"),
            "__Host-session=abc; HttpOnly; SameSite=Lax; Path=/; Max-Age=2592000; Secure"
        );
        assert_eq!(
            csrf_cookie(&prod, "xyz"),
            "__Host-csrf=xyz; SameSite=Lax; Path=/; Max-Age=2592000; Secure"
        );
        assert_eq!(
            clear_session_cookie(&prod),
            "__Host-session=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0; Secure"
        );
        assert_eq!(
            clear_csrf_cookie(&prod),
            "__Host-csrf=; SameSite=Lax; Path=/; Max-Age=0; Secure"
        );
    }

    #[test]
    fn parsing_takes_the_first_well_formed_pair() {
        let map = headers(&["junk; session=one; csrf=c ;session=two"]);
        assert_eq!(read_cookie(&map, "session"), Some("one"));
        assert_eq!(read_cookie(&map, "csrf"), Some("c"));
        assert_eq!(read_cookie(&map, "junk"), None);
        assert_eq!(read_cookie(&map, "other"), None);
        assert_eq!(
            read_cookie(&headers(&["a=1;;=x;session="]), "session"),
            Some("")
        );
        assert_eq!(read_cookie(&headers(&["a=b=c"]), "a"), Some("b=c"));
        assert_eq!(read_cookie(&HeaderMap::new(), "session"), None);
    }

    #[test]
    fn only_the_first_cookie_header_is_read() {
        let map = headers(&["a=1", "session=late"]);
        assert_eq!(read_cookie(&map, "a"), Some("1"));
        assert_eq!(read_cookie(&map, "session"), None);
    }

    #[test]
    fn device_cookies_are_strict_and_last_a_year() {
        assert_eq!(
            device_cookie(&settings("development"), "abc"),
            "device=abc; HttpOnly; SameSite=Strict; Path=/; Max-Age=31536000"
        );
        assert_eq!(
            device_cookie(&settings("production"), "abc"),
            "__Host-device=abc; HttpOnly; SameSite=Strict; Path=/; Max-Age=31536000; Secure"
        );
        let token = Token::generate();
        let dev = settings("test");
        let cookie = format!("session=x; device={}", token.encode());
        let map = headers(&[cookie.as_str()]);
        assert_eq!(device_token(&map, &dev), Some(token.clone()));
        assert_eq!(device_token(&map, &settings("production")), None);
        assert_eq!(device_token(&headers(&["device=garbage"]), &dev), None);
        assert_eq!(device_name(&settings("production")), "__Host-device");
    }

    #[test]
    fn names_differ_by_environment() {
        assert_eq!(session_name(&settings("test")), "session");
        assert_eq!(csrf_name(&settings("test")), "csrf");
        assert_eq!(session_name(&settings("production")), "__Host-session");
        assert_eq!(csrf_name(&settings("production")), "__Host-csrf");
    }
}
