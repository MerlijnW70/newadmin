# 001: Backend Skeleton: Workspace, Errors, Config, Secure HTTP Shell

## Overview
This is the first code in the repository. It sets up a Rust Cargo workspace under `backend/` and an HTTP server that does almost nothing yet, but has security and error handling in place from the start. Every later job builds on it.

Ground rules for this job and every later one:
- **Build only what this spec lists.** No extra endpoints, crates, dependencies, features or files.
- **Keep Rust files short.** No Rust file may be longer than 500 lines.
- **Keep the product name in one place.** It appears only in `app.toml`. Crate names, binary names, environment variables and code are neutral.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/clippy.toml
backend/rustfmt.toml
backend/crates/kernel/Cargo.toml
backend/crates/kernel/src/lib.rs
backend/crates/kernel/src/error.rs
backend/crates/config/Cargo.toml
backend/crates/config/src/lib.rs
backend/crates/config/src/identity.rs
backend/crates/config/src/settings.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/lib.rs
backend/crates/api/src/error_response.rs
backend/crates/api/src/request_id.rs
backend/crates/api/src/security.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/health.rs
backend/crates/api/src/routes/meta.rs
backend/crates/api/tests/http.rs
backend/crates/server/Cargo.toml
backend/crates/server/src/main.rs
tools/check-file-size.mjs
```

```lightjob-gate
cargo fmt --manifest-path backend/Cargo.toml --all -- --check
cargo clippy --manifest-path backend/Cargo.toml --workspace --all-targets --locked -- -D warnings
cargo test --manifest-path backend/Cargo.toml --workspace --locked
node tools/check-file-size.mjs
```

## Requirements

### R1: Workspace
- **Layout.** `backend/Cargo.toml` is a virtual workspace (resolver 3, edition 2024) with four members: `crates/kernel`, `crates/config`, `crates/api` and `crates/server`. Commit `backend/Cargo.lock`.
- **Shared dependencies.** Declare them in `[workspace.dependencies]`. Only these are allowed:
  - runtime: `axum` 0.8, `tokio` (features `macros`, `rt-multi-thread`, `net`, `signal`, `time`), `tower` 0.5, `tower-http` (features `limit`, `timeout`, `trace`, `set-header`, `request-id`), `serde` (with `derive`), `serde_json`, `toml`, `thiserror` 2, `tracing`, `tracing-subscriber` (features `env-filter`, `json`), `uuid` (feature `v4`);
  - dev-only: `http-body-util`, plus `tower` with feature `util`.
- **Lints.** Set these in `[workspace.lints]` and inherit them in every crate:
  - `rust.unsafe_code = "forbid"`
  - `clippy.unwrap_used = "deny"`
  - `clippy.expect_used = "deny"`
  - `clippy.panic = "deny"`
  - `clippy.todo = "deny"`
- **Test allowances.** `backend/clippy.toml` sets `allow-unwrap-in-tests = true` and `allow-expect-in-tests = true`.
- **Formatting.** `backend/rustfmt.toml` sets only `edition = "2024"`.

### R2: `kernel` crate, errors
- **The error type.** `kernel::error::AppError` is a `thiserror` enum with these variants:
  - `BadRequest { code: &'static str, message: String }`
  - `Validation { fields: Vec<FieldError> }`, where `FieldError { field: String, code: &'static str, message: String }`
  - `Unauthorized`
  - `Forbidden`
  - `NotFound`
  - `Conflict { code: &'static str, message: String }`
  - `PayloadTooLarge`
  - `RateLimited`
  - `Timeout`
  - `Internal(String)`: the string is for logs only and is never sent to clients.
- **Status codes.** `AppError::status_code() -> u16` maps the variants in order to 400, 422, 401, 403, 404, 409, 413, 429, 408 and 500.
- **Error codes.** `AppError::code() -> &'static str` returns a stable snake_case code: the given `code` for `BadRequest` and `Conflict`; `"validation_failed"`, `"unauthorized"`, `"forbidden"`, `"not_found"`, `"payload_too_large"`, `"rate_limited"`, `"timeout"` and `"internal"` for the others.
- **Result alias.** `kernel::AppResult<T> = Result<T, AppError>`. `kernel` has no HTTP or axum dependency.

### R3: `config` crate, identity and settings
- **Identity file.** `config::identity::AppIdentity { name: String, slug: String }` is loaded from `app.toml`, from the `[app]` table with `name` and `slug`.
- **Where the file comes from.** The path is `APP_IDENTITY_FILE` if set. Otherwise the loader searches for `app.toml` in the current directory and up to 3 parent directories.
- **Identity validation:**
  - the name is 1–60 characters after trimming;
  - the slug matches `^[a-z][a-z0-9-]{1,39}$`.
- **Settings.** `config::settings::Settings` is read from the environment:
  - `APP_BIND`: socket address, default `127.0.0.1:8080`.
  - `APP_ENV`: one of `development`, `test` or `production`, default `development`.
  - `APP_BODY_LIMIT_BYTES`: default `1048576`, allowed range 1024–10485760.
  - `APP_REQUEST_TIMEOUT_SECS`: default `30`, allowed range 1–300.
  - `APP_LOG`: a tracing filter, default `info`.
- **Errors, not panics.** Loading returns `Result<_, ConfigError>` (thiserror). Each error message names the variable or file that is wrong. Nothing panics.
- **Testability.** The settings loader takes the variables as an injectable `&dyn Fn(&str) -> Option<String>` lookup, so tests never change the process environment.
- **`config::load()`** returns `(AppIdentity, Settings)`.

### R4: `api` crate, router and HTTP shell
- **Router.** `api::build_router(state: AppState) -> axum::Router`. `AppState` is `Clone` and holds the `AppIdentity`, the `Settings` and the start `Instant`.
- **Routes:**
  - `GET /health` returns 200 with `{"status":"ok"}`.
  - `GET /api/v1/meta` returns 200 with `{"name": <identity.name>, "slug": <identity.slug>, "version": env!("CARGO_PKG_VERSION")}`.
  - Any other path returns a JSON 404 error (R5).
  - A wrong method on a known path returns a JSON 405 error with code `"method_not_allowed"`.
- **Layers.** The layers live in a public `api::apply_layers(router: Router, state: &AppState) -> Router`. `build_router` = the routes plus `apply_layers`. This lets tests wrap test-only routes in exactly the same layers. From outermost in:
  1. Request ID (R6).
  2. Tracing span per request: method, path, status, latency and request ID. Never headers or bodies.
  3. Security headers (R7).
  4. Timeout from settings. A timeout returns the JSON `Timeout` error.
  5. Body limit from settings. An oversized body returns the JSON `PayloadTooLarge` error.

### R5: JSON errors
- **`IntoResponse` for `AppError`** (in `error_response.rs`, through a newtype or a local trait). The body is `{"error":{"code":..., "message":..., "request_id":..., "fields":[...]}}`.
  - `fields` is present only for `Validation`.
  - `message` is a fixed, human-readable English text per variant. For `BadRequest` and `Conflict` it is the given message.
  - `Internal` always returns the message `"Internal server error"`. Its string is logged at `error` level with the request ID and never appears in the response.
- **Every error is JSON.** All error responses from the router (404, 405, 408, 413, 500) use this JSON shape with `content-type: application/json`.
- **Panics in handlers.** A panic inside a handler becomes a JSON 500 `internal` response. Use `tower-http`'s catch-panic behaviour, or an equivalent within the allowed features; if a feature has to be added to `tower-http` for this, the only one allowed is `catch-panic`. The server process keeps running.

### R6: Request ID
- **Accepting an incoming ID.** An incoming `x-request-id` is kept if it is 1–64 characters of `[A-Za-z0-9-]`.
- **Generating one.** Otherwise a UUID v4 is generated.
- **Where it appears.** The ID is returned in the response `x-request-id` header and appears in error bodies and log lines.

### R7: Security headers
Every response, including errors, carries:
- `x-content-type-options: nosniff`
- `x-frame-options: DENY`
- `referrer-policy: no-referrer`
- `content-security-policy: default-src 'none'; frame-ancestors 'none'`
- `cross-origin-resource-policy: same-origin`
- `cache-control: no-store`

When `APP_ENV=production`, responses also carry `strict-transport-security: max-age=63072000; includeSubDomains`.

### R8: `server` binary
- **Startup.** The binary is named `server`. Its `main` loads the config, initializes tracing (JSON logs in production, readable logs otherwise, using the filter from `APP_LOG`), builds the router, binds `APP_BIND`, and serves with graceful shutdown on Ctrl+C or SIGTERM.
- **Startup failure.** A config or bind error is logged and printed to stderr, the process exits with code 1, and there is no panic or backtrace.
- **Product name.** `main.rs` contains no product name. It logs the name from the identity at startup.

### R9: File-size gate
`tools/check-file-size.mjs` (Node, no dependencies):
- **Scope.** It scans `backend/**/*.rs`, skipping `target/`.
- **Check.** It counts lines. Any file over 500 lines is printed with its count and makes the script exit 1. Otherwise it prints the number of checked files and exits 0.

### R10: Tests
- **Unit tests in `kernel`.** Every variant's status and code.
- **Unit tests in `config`:**
  - identity parse, both valid and invalid name and slug;
  - settings defaults;
  - every out-of-range or invalid variable produces a named `ConfigError`;
  - an identity file is found when it is in a parent directory, using a temp dir created with std only.
- **Integration tests in `api/tests/http.rs`.** Drive the router with `tower::ServiceExt::oneshot`, covering E1–E9.

## Edge cases

E1: `GET /health` returns 200 `{"status":"ok"}` and all R7 headers. It has no HSTS outside production.
E2: `GET /api/v1/meta` returns the name and slug from the given identity. With a test identity `{name:"Test App", slug:"test-app"}`, the body has `"name":"Test App"`.
E3: `GET /nope` returns 404 with `{"error":{"code":"not_found",...}}`, `content-type: application/json`, the R7 headers and a request ID.
E4: `POST /health` returns 405 with code `"method_not_allowed"`.
E5: A request body larger than `APP_BODY_LIMIT_BYTES`, sent to a route that reads a body, returns 413 `payload_too_large`. To exercise this, the test file may define a test-only route wrapped with `apply_layers`. That route is not registered in `build_router`.
E6: A valid incoming `x-request-id: abc-123` is echoed back. An invalid one, such as `x-request-id: <script>` or a value of 65+ characters, is replaced by a generated UUID.
E7: With `APP_ENV=production` settings, responses include `strict-transport-security`.
E8: A handler that returns `AppError::Internal("db password=secret")` responds 500 with message `"Internal server error"`. The body does not contain `secret`.
E9: A handler that panics responds with a JSON 500 `internal`, and the next request still succeeds. This route is test-only, as in E5.
E10: `APP_BODY_LIMIT_BYTES=10` (below 1024) and `APP_ENV=staging` each produce a `ConfigError` naming the variable.

## Deviations
None.
