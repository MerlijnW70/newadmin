use std::cmp::Ordering;
use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use kernel::AppError;
use sha1::{Digest, Sha1};

pub const HASH_CHARS: usize = 40;
pub const MAX_LINE_BYTES: u64 = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BreachListError {
    Unreadable(String),
    Empty,
    InvalidFirstLine,
    InvalidLastLine,
    OutOfOrder,
}

impl fmt::Display for BreachListError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BreachListError::Unreadable(detail) => write!(f, "cannot read the file: {detail}"),
            BreachListError::Empty => f.write_str("the file is empty"),
            BreachListError::InvalidFirstLine => {
                f.write_str("the first line is not 40 hex characters optionally followed by :count")
            }
            BreachListError::InvalidLastLine => {
                f.write_str("the last line is not 40 hex characters optionally followed by :count")
            }
            BreachListError::OutOfOrder => {
                f.write_str("the first hash is greater than the last; the file is not sorted")
            }
        }
    }
}

#[derive(Debug)]
pub struct BreachList {
    path: PathBuf,
    size: u64,
}

fn unreadable(error: std::io::Error) -> BreachListError {
    BreachListError::Unreadable(error.to_string())
}

fn trim_line(line: &[u8]) -> &[u8] {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    line.strip_suffix(b"\r").unwrap_or(line)
}

pub fn parse_hash(line: &[u8]) -> Option<[u8; HASH_CHARS]> {
    let line = trim_line(line);
    let split = line
        .iter()
        .position(|&byte| byte == b':')
        .and_then(|at| line.split_at_checked(at));
    let (hash, count) = match split {
        Some((hash, rest)) => (hash, rest.get(1..)),
        None => (line, None),
    };
    if let Some(count) = count
        && (count.is_empty() || !count.iter().all(u8::is_ascii_digit))
    {
        return None;
    }
    let hash: [u8; HASH_CHARS] = hash.try_into().ok()?;
    hash.iter()
        .all(u8::is_ascii_hexdigit)
        .then(|| hash.map(|byte| byte.to_ascii_uppercase()))
}

fn hex_digit(nibble: u8) -> u8 {
    if nibble < 10 {
        b'0' + nibble
    } else {
        b'A' + nibble - 10
    }
}

pub fn sha1_hex(password: &str) -> [u8; HASH_CHARS] {
    let digest = Sha1::digest(password.as_bytes());
    let mut hex = [0u8; HASH_CHARS];
    for (pair, byte) in hex.chunks_exact_mut(2).zip(digest.iter()) {
        if let [high, low] = pair {
            *high = hex_digit(byte >> 4);
            *low = hex_digit(byte & 0x0f);
        }
    }
    hex
}

fn last_line(file: &mut File, size: u64) -> Result<Vec<u8>, BreachListError> {
    let start = size.saturating_sub(MAX_LINE_BYTES);
    file.seek(SeekFrom::Start(start)).map_err(unreadable)?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).map_err(unreadable)?;
    let body = trim_line(&tail);
    let last = body
        .iter()
        .rposition(|&byte| byte == b'\n')
        .and_then(|at| body.get(at + 1..));
    match last {
        Some(last) => Ok(last.to_vec()),
        None if start == 0 => Ok(body.to_vec()),
        None => Err(BreachListError::InvalidLastLine),
    }
}

fn malformed() -> AppError {
    AppError::Internal("the breached password list has a malformed line".into())
}

fn io_error(error: std::io::Error) -> AppError {
    AppError::Internal(format!("cannot read the breached password list: {error}"))
}

fn line_start(reader: &mut BufReader<File>, at: u64) -> Result<u64, AppError> {
    if at == 0 {
        reader.seek(SeekFrom::Start(0)).map_err(io_error)?;
        return Ok(0);
    }
    reader.seek(SeekFrom::Start(at - 1)).map_err(io_error)?;
    let mut skipped = Vec::new();
    let read = reader.read_until(b'\n', &mut skipped).map_err(io_error)?;
    Ok(at - 1 + read as u64)
}

impl BreachList {
    pub fn open(path: &Path) -> Result<BreachList, BreachListError> {
        let mut file = File::open(path).map_err(unreadable)?;
        let size = file.metadata().map_err(unreadable)?.len();
        if size == 0 {
            return Err(BreachListError::Empty);
        }
        let mut first = Vec::new();
        BufReader::new(&mut file)
            .take(MAX_LINE_BYTES)
            .read_until(b'\n', &mut first)
            .map_err(unreadable)?;
        let whole = first.ends_with(b"\n") || first.len() as u64 == size;
        let first = parse_hash(&first)
            .filter(|_| whole)
            .ok_or(BreachListError::InvalidFirstLine)?;
        let last = last_line(&mut file, size)?;
        let last = parse_hash(&last).ok_or(BreachListError::InvalidLastLine)?;
        if first > last {
            return Err(BreachListError::OutOfOrder);
        }
        Ok(BreachList {
            path: path.to_path_buf(),
            size,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn contains(&self, password: &str) -> Result<bool, AppError> {
        let target = sha1_hex(password);
        let mut reader = BufReader::new(File::open(&self.path).map_err(io_error)?);
        let (mut low, mut high) = (0u64, self.size);
        let mut line = Vec::new();
        while low < high {
            let middle = low + (high - low) / 2;
            let start = line_start(&mut reader, middle)?;
            if start >= high {
                high = middle;
                continue;
            }
            line.clear();
            let read = reader.read_until(b'\n', &mut line).map_err(io_error)?;
            let hash = parse_hash(&line).ok_or_else(malformed)?;
            match hash.cmp(&target) {
                Ordering::Equal => return Ok(true),
                Ordering::Less => low = start + read as u64,
                Ordering::Greater => high = start,
            }
        }
        Ok(false)
    }
}
