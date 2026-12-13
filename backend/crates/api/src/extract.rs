use axum::body::Bytes;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{FromRequest, FromRequestParts, Path, Query, Request};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use kernel::codes::{INVALID_BODY, INVALID_PARAMETER, INVALID_VALUE};
use kernel::{AppError, FieldError};
use serde::de::DeserializeOwned;
use serde_path_to_error::Segment;

use crate::ApiError;

const BODY_FIELD: &str = "body";

#[derive(Debug, Clone, Copy, Default)]
pub struct ApiJson<T>(pub T);

#[derive(Debug, Clone, Copy, Default)]
pub struct ApiPath<T>(pub T);

#[derive(Debug, Clone, Copy, Default)]
pub struct ApiQuery<T>(pub T);

pub fn invalid_body() -> AppError {
    AppError::BadRequest {
        code: INVALID_BODY,
        message: "The request body could not be read".into(),
    }
}

pub fn invalid_parameter() -> AppError {
    AppError::BadRequest {
        code: INVALID_PARAMETER,
        message: "A path or query value is invalid".into(),
    }
}

fn invalid_value(field: String) -> AppError {
    AppError::Validation {
        fields: vec![FieldError {
            field,
            code: INVALID_VALUE,
            detail: None,
            message: "This value is not valid".into(),
        }],
    }
}

pub fn is_json(headers: &HeaderMap) -> bool {
    let Some(value) = headers.get(header::CONTENT_TYPE) else {
        return false;
    };
    let Ok(text) = value.to_str() else {
        return false;
    };
    let essence = text.split(';').next().unwrap_or_default().trim();
    let essence = essence.to_ascii_lowercase();
    essence == "application/json"
        || (essence.starts_with("application/") && essence.ends_with("+json"))
}

pub fn parse_json<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, AppError> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let value = serde_path_to_error::deserialize(&mut deserializer).map_err(|error| {
        if error.inner().is_data() {
            invalid_value(field_of(error.path()))
        } else {
            invalid_body()
        }
    })?;
    deserializer.end().map_err(|_| invalid_body())?;
    Ok(value)
}

fn field_of(path: &serde_path_to_error::Path) -> String {
    if path
        .iter()
        .all(|segment| matches!(segment, Segment::Unknown))
    {
        BODY_FIELD.to_string()
    } else {
        path.to_string()
    }
}

impl<T, S> FromRequest<S> for ApiJson<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        if !is_json(request.headers()) {
            return Err(ApiError(AppError::UnsupportedMediaType));
        }
        let bytes =
            Bytes::from_request(request, state)
                .await
                .map_err(|rejection| match rejection.status() {
                    StatusCode::PAYLOAD_TOO_LARGE => ApiError(AppError::PayloadTooLarge),
                    _ => ApiError(invalid_body()),
                })?;
        Ok(ApiJson(parse_json(&bytes)?))
    }
}

pub fn path_error(rejection: &PathRejection) -> AppError {
    if rejection.status().is_client_error() {
        invalid_parameter()
    } else {
        AppError::Internal(rejection.body_text())
    }
}

impl<T, S> FromRequestParts<S> for ApiPath<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Path::<T>::from_request_parts(parts, state)
            .await
            .map(|Path(value)| ApiPath(value))
            .map_err(|rejection| ApiError(path_error(&rejection)))
    }
}

impl<T, S> FromRequestParts<S> for ApiQuery<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Query::<T>::from_request_parts(parts, state)
            .await
            .map(|Query(value)| ApiQuery(value))
            .map_err(|_: QueryRejection| ApiError(invalid_parameter()))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use axum::http::HeaderValue;
    use serde::Deserialize;

    #[derive(Debug, Deserialize)]
    struct Line {
        quantity: u32,
    }

    #[derive(Debug, Deserialize)]
    struct Body {
        email: String,
        #[serde(default)]
        lines: Vec<Line>,
        #[serde(default)]
        labels: BTreeMap<String, u8>,
    }

    fn field(text: &str) -> Result<String, AppError> {
        match parse_json::<Body>(text.as_bytes()) {
            Err(AppError::Validation { fields }) => Ok(fields[0].field.clone()),
            Err(other) => Err(other),
            Ok(_) => Err(AppError::NotFound),
        }
    }

    #[test]
    fn a_data_error_names_the_reported_path_or_the_body() {
        assert_eq!(field(r#"{"email":5}"#), Ok("email".into()));
        assert_eq!(
            field(r#"{"email":"a","lines":[{"quantity":-1}]}"#),
            Ok("lines[0].quantity".into())
        );
        assert_eq!(
            field(r#"{"email":"a","labels":{"x":"y"}}"#),
            Ok("labels.x".into())
        );
        assert_eq!(field(r#"{"lines":[]}"#), Ok("body".into()));
        assert_eq!(field("[1]"), Ok("[0]".into()));
        assert_eq!(field(r#""text""#), Ok("body".into()));
    }

    #[test]
    fn a_data_error_has_one_invalid_value_field() {
        let error = parse_json::<Body>(br#"{"email":5}"#).unwrap_err();
        assert_eq!(error, invalid_value("email".into()));
        assert_eq!(error.status_code(), 422);
    }

    #[test]
    fn unreadable_json_is_an_invalid_body() {
        for text in ["", r#"{"email":"#, r#"{"email":"a"} x"#, "nope"] {
            assert_eq!(field(text), Err(invalid_body()), "{text}");
        }
        let text = br#"{"email":"a","lines":[{"quantity":2}],"labels":{"x":3}}"#;
        let body = parse_json::<Body>(text).unwrap();
        let quantities: Vec<u32> = body.lines.iter().map(|line| line.quantity).collect();
        assert_eq!(
            (body.email.as_str(), quantities, body.labels.get("x")),
            ("a", vec![2], Some(&3))
        );
    }

    #[test]
    fn json_content_types_are_recognized() {
        let cases = [
            ("application/json", true),
            ("Application/JSON; charset=utf-8", true),
            ("application/problem+json", true),
            ("text/plain", false),
            ("application/jsonx", false),
            ("text/plain+json", false),
            ("application/xml", false),
        ];
        for (value, expected) in cases {
            let mut headers = HeaderMap::new();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(value));
            assert_eq!(is_json(&headers), expected, "{value}");
        }
        assert!(!is_json(&HeaderMap::new()));
        let mut binary = HeaderMap::new();
        binary.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_bytes(b"\xffjson").unwrap(),
        );
        assert!(!is_json(&binary));
    }

    #[test]
    fn the_errors_carry_their_codes() {
        assert_eq!(invalid_body().code(), INVALID_BODY);
        assert_eq!(invalid_parameter().code(), INVALID_PARAMETER);
        assert_eq!(invalid_body().status_code(), 400);
        assert_eq!(invalid_parameter().status_code(), 400);
    }
}
