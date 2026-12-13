use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderName, HeaderValue, Method, Response, StatusCode, Uri};
use axum::routing::any;
use config::WebSettings;

pub const WEB_HEADERS: [(&str, &str); 5] = [
    (
        "content-security-policy",
        "default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'",
    ),
    ("x-frame-options", "DENY"),
    ("referrer-policy", "no-referrer"),
    ("x-content-type-options", "nosniff"),
    (
        "permissions-policy",
        "camera=(), microphone=(), geolocation=()",
    ),
];

pub const IMMUTABLE: &str = "public, max-age=31536000, immutable";
pub const NO_CACHE: &str = "no-cache";
pub const RESERVED_ROUTES: [&str; 3] = ["/api/{*rest}", "/mcp/{*rest}", "/.well-known/{*rest}"];

const INDEX: &str = "index.html";
const ASSETS: &str = "assets";
const CONTENT_TYPES: [(&str, &str); 16] = [
    ("html", "text/html; charset=utf-8"),
    ("js", "text/javascript; charset=utf-8"),
    ("mjs", "text/javascript; charset=utf-8"),
    ("css", "text/css; charset=utf-8"),
    ("json", "application/json"),
    ("map", "application/json"),
    ("webmanifest", "application/manifest+json"),
    ("txt", "text/plain; charset=utf-8"),
    ("svg", "image/svg+xml"),
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("ico", "image/x-icon"),
    ("woff2", "font/woff2"),
];
const OCTET_STREAM: &str = "application/octet-stream";

pub fn reserve<S: Clone + Send + Sync + 'static>(router: Router<S>) -> Router<S> {
    RESERVED_ROUTES.iter().fold(router, |router, path| {
        router.route(path, any(|| async { StatusCode::NOT_FOUND }))
    })
}

pub fn serve(router: Router, web: &WebSettings) -> Router {
    let Some(root) = web.dist_dir.clone() else {
        return router;
    };
    let root = Arc::new(root);
    router.fallback(move |method: Method, uri: Uri| {
        let root = Arc::clone(&root);
        async move { respond(&root, &method, uri.path()).await }
    })
}

async fn respond(root: &Path, method: &Method, path: &str) -> Response<Body> {
    if method != Method::GET && method != Method::HEAD {
        return reply(StatusCode::NOT_FOUND, NO_CACHE, OCTET_STREAM, Vec::new());
    }
    if let Some((file, cache)) = existing(root, path).await
        && let Ok(bytes) = tokio::fs::read(&file).await
    {
        return reply(StatusCode::OK, cache, content_type(&file), bytes);
    }
    match tokio::fs::read(root.join(INDEX)).await {
        Ok(bytes) => reply(
            StatusCode::OK,
            NO_CACHE,
            content_type(Path::new(INDEX)),
            bytes,
        ),
        Err(_) => reply(StatusCode::NOT_FOUND, NO_CACHE, OCTET_STREAM, Vec::new()),
    }
}

async fn existing(root: &Path, path: &str) -> Option<(PathBuf, &'static str)> {
    let relative = relative_path(path)?;
    let base = tokio::fs::canonicalize(root).await.ok()?;
    let file = tokio::fs::canonicalize(base.join(&relative)).await.ok()?;
    let metadata = tokio::fs::metadata(&file).await.ok()?;
    if !file.starts_with(&base) || !metadata.is_file() {
        return None;
    }
    let cache = match relative.components().next() {
        Some(Component::Normal(first)) if first == ASSETS => IMMUTABLE,
        _ => NO_CACHE,
    };
    Some((file, cache))
}

pub fn relative_path(path: &str) -> Option<PathBuf> {
    let decoded = percent_decode(path)?;
    let relative: PathBuf = decoded.split('/').collect();
    relative
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
        .then_some(relative)
}

pub fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let pair = text.get(index + 1..index + 3)?;
            if !pair.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return None;
            }
            decoded.push(u8::from_str_radix(pair, 16).ok()?);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

pub fn content_type(file: &Path) -> &'static str {
    let extension = file
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    CONTENT_TYPES
        .iter()
        .find(|(known, _)| *known == extension)
        .map_or(OCTET_STREAM, |(_, content_type)| content_type)
}

fn reply(
    status: StatusCode,
    cache: &'static str,
    content_type: &'static str,
    bytes: Vec<u8>,
) -> Response<Body> {
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    for (name, value) in WEB_HEADERS {
        headers.insert(
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        );
    }
    headers.insert(CACHE_CONTROL, HeaderValue::from_static(cache));
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
}
