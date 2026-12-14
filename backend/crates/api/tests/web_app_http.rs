#![cfg(test)]

use std::fs;
use std::path::{Path, PathBuf};

use api::web_app::{IMMUTABLE, NO_CACHE, WEB_HEADERS, content_type, percent_decode, relative_path};
use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use config::{AppIdentity, Settings};
use http_body_util::BodyExt;
use serde_json::Value;
use tower::ServiceExt;

const INDEX: &str = "<!doctype html><html lang=\"nl\"><title>fake</title></html>";
const SCRIPT: &str = "console.log(\"fake\");";
const ROBOTS: &str = "User-agent: *";
const SPACED: &str = "spaced file";
const SECRET: &str = "outside secret";
const API_CSP: &str = "default-src 'none'; frame-ancestors 'none'; sandbox";

struct Build {
    base: PathBuf,
    dist: PathBuf,
}

impl Drop for Build {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.base) {
            eprintln!("cannot remove {}: {error}", self.base.display());
        }
    }
}

fn fake_build(with_index: bool) -> Build {
    let base = std::env::temp_dir().join(format!("web-app-{}", uuid::Uuid::new_v4()));
    let dist = base.join("dist");
    fs::create_dir_all(dist.join("assets")).unwrap();
    fs::create_dir_all(base.join("outside")).unwrap();
    if with_index {
        fs::write(dist.join("index.html"), INDEX).unwrap();
    }
    fs::write(dist.join("assets").join("app-abc123.js"), SCRIPT).unwrap();
    fs::write(dist.join("robots.txt"), ROBOTS).unwrap();
    fs::write(dist.join("a b.txt"), SPACED).unwrap();
    fs::write(base.join("secret.txt"), SECRET).unwrap();
    fs::write(base.join("outside").join("secret.txt"), SECRET).unwrap();
    link_dir(&base.join("outside"), &dist.join("escape"));
    Build { base, dist }
}

#[cfg(windows)]
fn link_dir(target: &Path, link: &Path) {
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap()
        .status;
    assert!(status.success());
}

#[cfg(unix)]
fn link_dir(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

fn app(dist: Option<&Path>) -> Router {
    let value = dist.map(|dist| dist.display().to_string());
    let settings = Settings::from_lookup(&move |name: &str| {
        (name == "APP_WEB_DIST_DIR")
            .then(|| value.clone())
            .flatten()
    })
    .unwrap();
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    build_router(AppState::new(identity, settings, None))
}

struct Reply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    body: String,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|value| value.to_str().ok())
    }

    fn assert_web(&self, cache: &str) {
        for (name, value) in WEB_HEADERS {
            assert_eq!(self.header(name), Some(value), "{name}");
        }
        assert_eq!(self.header("cache-control"), Some(cache));
        assert_eq!(self.header("cross-origin-resource-policy"), None);
        assert!(self.header("x-request-id").is_some_and(|id| !id.is_empty()));
    }

    fn assert_index(&self) {
        assert_eq!(self.status, StatusCode::OK);
        assert_eq!(self.body, INDEX);
        assert_eq!(
            self.header("content-type"),
            Some("text/html; charset=utf-8")
        );
        self.assert_web(NO_CACHE);
    }

    fn assert_api_not_found(&self) {
        assert_eq!(self.status, StatusCode::NOT_FOUND);
        let body: Value = serde_json::from_str(&self.body).unwrap();
        assert_eq!(body["error"]["code"], "not_found");
        assert_eq!(self.header("content-security-policy"), Some(API_CSP));
        assert_eq!(self.header("cache-control"), Some("no-store"));
    }
}

async fn send(app: &Router, method: Method, uri: &str) -> Reply {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = String::from_utf8(bytes.to_vec()).unwrap();
    Reply {
        status,
        headers,
        body,
    }
}

async fn get(app: &Router, uri: &str) -> Reply {
    send(app, Method::GET, uri).await
}

#[tokio::test]
async fn e3_the_app_shell_and_assets_are_served_with_the_web_headers() {
    let build = fake_build(true);
    let app = app(Some(&build.dist));
    for uri in [
        "/",
        "/oauth/consent",
        "/oauth/consent?request=abc",
        "/a/b/c",
    ] {
        get(&app, uri).await.assert_index();
    }
    let script = get(&app, "/assets/app-abc123.js").await;
    assert_eq!(script.status, StatusCode::OK);
    assert_eq!(script.body, SCRIPT);
    assert_eq!(
        script.header("content-type"),
        Some("text/javascript; charset=utf-8")
    );
    script.assert_web(IMMUTABLE);
    let robots = get(&app, "/robots.txt").await;
    assert_eq!(robots.body, ROBOTS);
    assert_eq!(
        robots.header("content-type"),
        Some("text/plain; charset=utf-8")
    );
    robots.assert_web(NO_CACHE);
    assert_eq!(get(&app, "/a%20b.txt").await.body, SPACED);
    get(&app, "/assets/missing.js").await.assert_index();
    get(&app, "/assets").await.assert_index();
    get(&app, "/index.html").await.assert_index();
    let head = send(&app, Method::HEAD, "/").await;
    assert_eq!(head.status, StatusCode::OK);
    head.assert_web(NO_CACHE);
}

#[tokio::test]
async fn e4_reserved_paths_keep_their_api_answers() {
    let build = fake_build(true);
    let app = app(Some(&build.dist));
    for uri in [
        "/api/v1/unknown",
        "/api/x",
        "/mcp/unknown",
        "/.well-known/unknown",
    ] {
        get(&app, uri).await.assert_api_not_found();
    }
    let health = get(&app, "/health").await;
    assert_eq!(health.status, StatusCode::OK);
    assert_ne!(health.body, INDEX);
    let token = get(&app, "/oauth/token").await;
    assert_eq!(token.status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(token.header("content-security-policy"), Some(API_CSP));
    let post = send(&app, Method::POST, "/somewhere").await;
    assert_eq!(post.status, StatusCode::NOT_FOUND);
    assert_eq!(post.body, "");
    post.assert_web(NO_CACHE);
}

#[tokio::test]
async fn e5_paths_never_resolve_outside_the_dist_dir() {
    let build = fake_build(true);
    let app = app(Some(&build.dist));
    for uri in [
        "/assets/../../secret.txt",
        "/assets/%2e%2e/%2e%2e/secret.txt",
        "/assets/%2E%2E%2F%2E%2E%2Fsecret.txt",
        "/..%2fsecret.txt",
        "/assets/..%5C..%5Csecret.txt",
        "/escape/secret.txt",
        "/%zz",
    ] {
        let reply = get(&app, uri).await;
        assert_ne!(reply.body, SECRET, "{uri}");
        reply.assert_index();
    }
    get(&app, "/assets/../robots.txt").await.assert_index();
    get(&app, "/assets/%2e%2e/robots.txt").await.assert_index();
}

#[tokio::test]
async fn r7_without_an_index_the_shell_is_a_plain_not_found() {
    let build = fake_build(false);
    let reply = get(&app(Some(&build.dist)), "/").await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.body, "");
    reply.assert_web(NO_CACHE);
}

#[tokio::test]
async fn r7_without_a_dist_dir_nothing_is_served() {
    let build = fake_build(true);
    let app = app(None);
    for uri in ["/", "/oauth/consent", "/robots.txt", "/api/v1/unknown"] {
        get(&app, uri).await.assert_api_not_found();
    }
    assert!(build.dist.join("index.html").exists());
}

#[test]
fn r7_percent_decoding_is_strict() {
    assert_eq!(percent_decode("/a%20b").as_deref(), Some("/a b"));
    assert_eq!(percent_decode("%2e%2E%2f").as_deref(), Some("../"));
    assert_eq!(percent_decode("plain").as_deref(), Some("plain"));
    for invalid in ["%", "%2", "%zz", "%+1", "%c3", "a%-1"] {
        assert_eq!(percent_decode(invalid), None, "{invalid}");
    }
    assert_eq!(percent_decode("%c3%a9").as_deref(), Some("\u{e9}"));
}

#[test]
fn r7_relative_paths_have_only_normal_parts() {
    assert_eq!(
        relative_path("/assets/app.js"),
        Some(Path::new("assets").join("app.js"))
    );
    assert_eq!(relative_path("/"), Some(PathBuf::new()));
    for unsafe_path in ["/..", "/assets/../x", "/%2e%2e/x", "/%zz"] {
        assert_eq!(relative_path(unsafe_path), None, "{unsafe_path}");
    }
}

#[test]
fn r7_content_types_follow_the_extension() {
    for (file, expected) in [
        ("index.html", "text/html; charset=utf-8"),
        ("app.js", "text/javascript; charset=utf-8"),
        ("app.mjs", "text/javascript; charset=utf-8"),
        ("app.css", "text/css; charset=utf-8"),
        ("data.json", "application/json"),
        ("app.js.map", "application/json"),
        ("site.webmanifest", "application/manifest+json"),
        ("robots.txt", "text/plain; charset=utf-8"),
        ("logo.svg", "image/svg+xml"),
        ("logo.png", "image/png"),
        ("logo.jpg", "image/jpeg"),
        ("logo.jpeg", "image/jpeg"),
        ("logo.gif", "image/gif"),
        ("logo.webp", "image/webp"),
        ("favicon.ico", "image/x-icon"),
        ("font.woff2", "font/woff2"),
        ("LOGO.PNG", "image/png"),
        ("archive.bin", "application/octet-stream"),
        ("README", "application/octet-stream"),
    ] {
        assert_eq!(content_type(Path::new(file)), expected, "{file}");
    }
}
