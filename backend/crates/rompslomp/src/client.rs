use std::fmt;
use std::time::Duration;

use kernel::Code;
use kernel::{AppError, AppResult};
use reqwest::StatusCode;
use reqwest::header::{ACCEPT, HeaderMap, HeaderValue, RETRY_AFTER};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::codes::{
    SOURCE_AUTH_FAILED, SOURCE_FORBIDDEN, SOURCE_NOT_FOUND, SOURCE_PLAN_LIMIT, SOURCE_RATE_LIMITED,
    SOURCE_TOO_LARGE, SOURCE_UNAVAILABLE,
};

pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
pub const PER_PAGE: usize = 100;
pub const MAX_PAGES: usize = 1000;
pub const MAX_RETRIES: usize = 5;
pub const MAX_RETRY_AFTER_SECS: u64 = 60;
pub const TOTAL_HEADER: &str = "x-total";

#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    pub fn new(value: &str) -> Self {
        Token(value.to_string())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

#[derive(Debug, Clone)]
pub struct RompslompClient {
    http: reqwest::Client,
    base_url: String,
    company_id: String,
    token: Token,
    max_pages: usize,
}

fn bad_request(code: Code, message: &str) -> AppError {
    AppError::BadRequest {
        code,
        message: message.into(),
    }
}

pub fn source_unavailable() -> AppError {
    bad_request(SOURCE_UNAVAILABLE, "Rompslomp could not be reached")
}

pub fn source_too_large() -> AppError {
    AppError::Conflict {
        code: SOURCE_TOO_LARGE,
        message: "Rompslomp holds more than 1000 pages of this resource".into(),
    }
}

pub fn source_rate_limited() -> AppError {
    bad_request(
        SOURCE_RATE_LIMITED,
        "Rompslomp kept limiting the request rate",
    )
}

pub fn status_error(status: StatusCode) -> AppError {
    match status.as_u16() {
        401 => bad_request(SOURCE_AUTH_FAILED, "Rompslomp rejected the token"),
        402 => bad_request(
            SOURCE_PLAN_LIMIT,
            "The Rompslomp plan does not allow API access",
        ),
        403 => bad_request(
            SOURCE_FORBIDDEN,
            "The token may not read this Rompslomp data",
        ),
        404 => bad_request(
            SOURCE_NOT_FOUND,
            "Rompslomp does not know this company or path",
        ),
        _ => source_unavailable(),
    }
}

pub fn retry_after(headers: &HeaderMap) -> Duration {
    let seconds = headers
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|text| text.trim().parse::<u64>().ok())
        .unwrap_or(0);
    Duration::from_secs(seconds.min(MAX_RETRY_AFTER_SECS))
}

pub fn total(headers: &HeaderMap) -> Option<usize> {
    let header = headers.get(TOTAL_HEADER)?;
    header.to_str().ok()?.trim().parse().ok()
}

impl RompslompClient {
    pub fn new(base_url: &str, token: &str, company_id: &str) -> AppResult<Self> {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        let http = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .default_headers(headers)
            .build()
            .map_err(|_| source_unavailable())?;
        Ok(RompslompClient {
            http,
            base_url: base_url.trim_end_matches('/').to_string(),
            company_id: company_id.to_string(),
            token: Token::new(token),
            max_pages: MAX_PAGES,
        })
    }

    pub fn with_page_cap(mut self, max_pages: usize) -> Self {
        self.max_pages = max_pages;
        self
    }

    fn url(&self, resource: &str) -> String {
        let base = &self.base_url;
        let company = &self.company_id;
        format!("{base}/api/v1/companies/{company}/{resource}")
    }

    async fn page<T: DeserializeOwned>(
        &self,
        resource: &str,
        query: &[(&str, &str)],
        page: usize,
    ) -> AppResult<(Vec<T>, Option<usize>)> {
        let numbers = [
            ("page", page.to_string()),
            ("per_page", PER_PAGE.to_string()),
        ];
        let mut retries = 0;
        loop {
            let response = self
                .http
                .get(self.url(resource))
                .bearer_auth(self.token.expose())
                .query(query)
                .query(&numbers)
                .send()
                .await
                .map_err(|_| source_unavailable())?;
            let status = response.status();
            if status == StatusCode::TOO_MANY_REQUESTS {
                if retries == MAX_RETRIES {
                    return Err(source_rate_limited());
                }
                retries += 1;
                tokio::time::sleep(retry_after(response.headers())).await;
                continue;
            }
            if !status.is_success() {
                return Err(status_error(status));
            }
            let total = total(response.headers());
            let mut body: Value = response.json().await.map_err(|_| source_unavailable())?;
            let items = body.get_mut(resource).map(Value::take);
            let items = items.ok_or_else(source_unavailable)?;
            let items = serde_json::from_value(items).map_err(|_| source_unavailable())?;
            return Ok((items, total));
        }
    }

    pub async fn get_all<T: DeserializeOwned>(
        &self,
        resource: &str,
        query: &[(&str, &str)],
    ) -> AppResult<Vec<T>> {
        let mut items = Vec::new();
        for page in 1..=self.max_pages {
            let (found, total) = self.page::<T>(resource, query, page).await?;
            if found.is_empty() {
                return Ok(items);
            }
            items.extend(found);
            if total.is_some_and(|total| items.len() >= total) {
                return Ok(items);
            }
        }
        Err(source_too_large())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(name: &'static str, value: &'static str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(name, HeaderValue::from_static(value));
        headers
    }

    #[test]
    fn retry_after_is_whole_seconds_capped_at_sixty() {
        let wait = |value| retry_after(&headers("retry-after", value));
        assert_eq!(wait("0"), Duration::ZERO);
        assert_eq!(wait(" 7 "), Duration::from_secs(7));
        assert_eq!(wait("60"), Duration::from_secs(60));
        assert_eq!(wait("61"), Duration::from_secs(60));
        assert_eq!(wait("soon"), Duration::ZERO);
        assert_eq!(retry_after(&HeaderMap::new()), Duration::ZERO);
    }

    #[test]
    fn total_reads_the_x_total_header() {
        assert_eq!(total(&headers("x-total", " 3 ")), Some(3));
        assert_eq!(total(&headers("x-total", "many")), None);
        assert_eq!(total(&HeaderMap::new()), None);
    }

    #[test]
    fn limits_are_the_documented_ones() {
        assert_eq!(REQUEST_TIMEOUT, Duration::from_secs(30));
        assert_eq!((PER_PAGE, MAX_PAGES, MAX_RETRIES), (100, 1000, 5));
        assert_eq!(MAX_RETRY_AFTER_SECS, 60);
    }

    #[test]
    fn statuses_map_to_stable_codes() {
        for (status, code) in [
            (401, "source_auth_failed"),
            (402, "source_plan_limit"),
            (403, "source_forbidden"),
            (404, "source_not_found"),
            (400, "source_unavailable"),
            (500, "source_unavailable"),
            (503, "source_unavailable"),
        ] {
            let error = status_error(StatusCode::from_u16(status).unwrap());
            assert_eq!(
                (error.code().as_str(), error.status_code()),
                (code, 400),
                "{status}"
            );
        }
        let large = source_too_large();
        assert_eq!(
            (large.code().as_str(), large.status_code()),
            ("source_too_large", 409)
        );
        let limited = source_rate_limited();
        assert_eq!(
            (limited.code().as_str(), limited.status_code()),
            ("source_rate_limited", 400)
        );
        assert_eq!(source_unavailable().code(), "source_unavailable");
    }

    #[test]
    fn tokens_never_show_in_debug_output() {
        let token = Token::new("test-token-not-real");
        assert_eq!(format!("{token:?}"), "***");
        assert_eq!(token.expose(), "test-token-not-real");
        let client =
            RompslompClient::new("http://127.0.0.1:9/", "test-token-not-real", "1").unwrap();
        let debug = format!("{client:?}");
        assert!(!debug.contains("test-token-not-real"), "{debug}");
        assert_eq!(
            client.url("contacts"),
            "http://127.0.0.1:9/api/v1/companies/1/contacts"
        );
    }
}
