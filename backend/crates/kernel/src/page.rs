use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use uuid::Uuid;

use crate::codes::INVALID_CURSOR;
use crate::{AppError, AppResult};

const MIN_LIMIT: i64 = 1;
const ID_BYTES: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageSize {
    pub default: i64,
    pub max: i64,
}

impl PageSize {
    pub const fn new(default: i64, max: i64) -> PageSize {
        PageSize { default, max }
    }

    pub fn limit(self, requested: Option<i64>) -> Limit {
        Limit::new(requested, self.default, self.max)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit(i64);

impl Limit {
    pub fn new(requested: Option<i64>, default: i64, max: i64) -> Limit {
        Limit(
            requested
                .unwrap_or(default)
                .clamp(MIN_LIMIT, max.max(MIN_LIMIT)),
        )
    }

    pub fn get(self) -> i64 {
        self.0
    }

    pub fn overfetch(self) -> i64 {
        self.0.saturating_add(1)
    }

    pub fn rows(self) -> usize {
        usize::try_from(self.0).unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offset(usize);

impl Offset {
    pub fn new(requested: Option<i64>) -> Offset {
        Offset(usize::try_from(requested.unwrap_or_default()).unwrap_or_default())
    }

    pub fn rows(self) -> usize {
        self.0
    }
}

pub fn invalid_cursor() -> AppError {
    AppError::BadRequest {
        code: INVALID_CURSOR,
        message: "The cursor is not valid".into(),
    }
}

pub fn encode_cursor(id: Uuid, key: &str) -> String {
    let mut bytes = id.as_bytes().to_vec();
    bytes.extend_from_slice(key.as_bytes());
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn decode_cursor(text: &str) -> AppResult<(Uuid, String)> {
    let bytes = URL_SAFE_NO_PAD.decode(text).map_err(|_| invalid_cursor())?;
    let (id, key) = bytes
        .split_first_chunk::<ID_BYTES>()
        .ok_or_else(invalid_cursor)?;
    let key = String::from_utf8(key.to_vec()).map_err(|_| invalid_cursor())?;
    Ok((Uuid::from_bytes(*id), key))
}

pub fn decode_id_cursor(text: &str) -> AppResult<Uuid> {
    match decode_cursor(text)? {
        (id, key) if key.is_empty() => Ok(id),
        _ => Err(invalid_cursor()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
}

impl<T> Page<T> {
    pub fn from_overfetch(mut rows: Vec<T>, limit: Limit, key: impl Fn(&T) -> String) -> Page<T> {
        let mut next_cursor = None;
        if rows.len() > limit.rows() {
            rows.truncate(limit.rows());
            next_cursor = rows.last().map(key);
        }
        Page {
            items: rows,
            next_cursor,
        }
    }
}
