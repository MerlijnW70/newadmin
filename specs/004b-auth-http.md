# 004b: Auth over HTTP: Endpoints, Secure Cookies, CSRF, Session Extractors

## Overview
This job builds on 004, which is merged. The `auth` crate already provides `signup`, `login`, `create_session`, `resolve_session`, `verify_csrf`, `revoke_session`, `set_active_organization`, `rotate` and `Token`. The `api` crate already has `routes::router()`, `AppState { identity, settings, started_at, db: Option<Db> }`, `build_router` and `apply_layers`.

This job exposes auth over HTTP. It adds:
- cookie-based sessions with a double-submit CSRF cookie;
- extractors that later handlers use to get the current user and tenant.

It also fixes a build gap: `sqlx::migrate!` does not rebuild when a migration file is added.

Ground rules, as before:
- Add only what is listed.
- No Rust file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No code comments.
- No product name outside `app.toml`.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/crates/auth/Cargo.toml
backend/crates/db/build.rs
backend/crates/db/Cargo.toml
backend/crates/config/src/settings.rs
backend/crates/kernel/src/error.rs
backend/crates/api/src/error_response.rs
backend/crates/auth/src/lib.rs
backend/crates/auth/src/account.rs
backend/crates/api/Cargo.toml
backend/crates/api/src/lib.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/auth.rs
backend/crates/api/src/session/mod.rs
backend/crates/api/src/session/cookies.rs
backend/crates/api/src/session/extract.rs
backend/crates/api/src/session/csrf.rs
backend/crates/api/tests/auth_http.rs
backend/crates/api/tests/http.rs
backend/crates/api/tests/ready.rs
backend/crates/auth/tests/auth.rs
backend/crates/server/src/main.rs
```

```lightjob-gate
docker compose -f infra/docker-compose.yml up -d --wait
cargo fmt --manifest-path backend/Cargo.toml --all -- --check
cargo clippy --manifest-path backend/Cargo.toml --workspace --all-targets --locked -- -D warnings
cargo test --manifest-path backend/Cargo.toml --workspace --locked
node tools/check-file-size.mjs
```

## Requirements

R1: Migration rebuild. `backend/crates/db/build.rs` prints `cargo:rerun-if-changed=../../migrations`, so that adding a migration file recompiles the embedded migrations. No other change to the db crate.

R2: Setting. `Settings` gains `allow_signup: bool` from `APP_ALLOW_SIGNUP`, which accepts `true` or `false`.
- The default is `true` in `development` and `test`, and `false` in `production`.
- Any other value is a `ConfigError` that names the variable.

R3: Account view (`auth/src/account.rs`).
- `load_account(db, UserId) -> Result<Account, AppError>` reads through `system_tx` and returns:
  - `Account { user: AccountUser { id, email, display_name }, organizations: Vec<AccountOrganization { id, name, slug, role: MembershipRole }> }`.
- The organizations are sorted by membership `created_at`.
- All of these types derive `serde::Serialize`. `role` is serialized as the `MembershipRole::as_str()` string. kernel itself is unchanged.
- `auth/Cargo.toml` may gain only `serde`. The root `backend/Cargo.toml` may gain only an `auth` workspace path entry.

R4: Cookies (`api/src/session/cookies.rs`). No new dependencies: parse and build cookie headers by hand, strictly.
- **Names.** In `production`, the session cookie is `__Host-session` and the CSRF cookie is `__Host-csrf`. Otherwise they are `session` and `csrf`.
- **Session cookie.** `HttpOnly; SameSite=Lax; Path=/; Max-Age=2592000`, plus `Secure` in production.
- **CSRF cookie.** The same attributes except **without** `HttpOnly`, so the web app can read it.
- **Clearing.** A cleared cookie has the same name and attributes, an empty value and `Max-Age=0`.
- **Parsing.** Read only the `Cookie` request header and split it on `;`. Ignore malformed pairs. If a name appears more than once, take the first.

R5: Extractors (`api/src/session/extract.rs`).
- **`CurrentSession`** gives `{ token: Token, info: SessionInfo }`. If any of the following holds, it rejects with a JSON 401 `unauthorized`:
  - the session cookie is missing;
  - the cookie does not decode;
  - the session does not resolve;
  - `db` is `None`.
- **`CurrentUser`** gives `{ user_id, session }`, through `CurrentSession`.
- **`CurrentTenant`** gives `{ user_id, tenant: TenantId, role: MembershipRole }`.
  - It requires an active organization. Without one, it rejects with a JSON 403 and code `no_active_organization`, via the new kernel variant from R6b.
  - It reads the role from `memberships` through `tenant_tx(tenant)`. If there is no membership, it rejects with 403 `forbidden`.

R6: CSRF (`api/src/session/csrf.rs`).
- **Scope.** A middleware applies to every request with a method other than GET, HEAD or OPTIONS that **carries a session cookie**.
- **Check.** The request must have an `x-csrf-token` header, and `verify_csrf` must pass against that session. Otherwise it responds with JSON 403 and code `csrf_failed`.
- **Without a session cookie**, the middleware passes the request through.
- **Register and login are exempt** even when a (possibly stale) session cookie is present. They never act on the existing session except to revoke it.
- **Where it runs.** The middleware is mounted in `build_router` around all routes, not inside `apply_layers`.
- **JSON only.** All auth POST bodies must be `application/json`. The axum `Json` extractor rejects anything else with 415, and `error_response` must render that status as the standard JSON error with code `unsupported_media_type` (R6b).

R6b: Error additions (kernel and `error_response`).
- **Denied variant.** `AppError` gains `Denied { code: &'static str }`: status 403, the given code, and the message "Access denied". Extractors and handlers use it for 403s with a specific code: `no_active_organization`, `csrf_failed` and `signup_disabled`.
- **Unsupported media type.** `AppError` gains `UnsupportedMediaType`: status 415, code `unsupported_media_type`, and the message "Unsupported media type". `error_response` maps a bare 415 response to it, the same way it already handles 404, 405, 408 and 413.
- **Existing tests.** The kernel unit tests for every variant are extended to cover the two new variants. No other change to kernel.

R7: Endpoints (`api/src/routes/auth.rs`), mounted under `/api/v1/auth`.
- **`POST /register`**, body `{email, password, display_name, organization_name}`.
  - When `allow_signup` is false, it responds 403 `signup_disabled`.
  - On success: 201, both cookies set, and a body of `{account, active_organization_id, csrf_token}`.
- **`POST /login`**, body `{email, password}`.
  - The client IP comes from axum `ConnectInfo<SocketAddr>` when present, and `"unknown"` otherwise.
  - If the request already carries a valid session cookie, that session is revoked first.
  - On success: 200, both cookies set, and the same body shape as register.
  - Errors are passed through unchanged: 401 `unauthorized`, 429 `rate_limited`, 422 `validation_failed`.
- **`POST /logout`** requires a session and CSRF. It revokes the session and clears both cookies. Response: 204.
- **`GET /session`** requires a session. Response: 200 `{account, active_organization_id}`.
- **`POST /switch-organization`**, body `{organization_id}`, requires a session and CSRF.
  - On success it runs `set_active_organization` and then `rotate`, sets new cookies, and responds 200 with the register body shape.
  - A non-member gets 403.
- **Security.** Responses never include session tokens in the body. The CSRF token in the body equals the CSRF cookie value.

R8: Server. The server serves with `into_make_service_with_connect_info::<SocketAddr>()`, so `ConnectInfo` is available.

R9: Tests (`api/tests/auth_http.rs`).
- Use a `TestDb`-backed `AppState`, drive requests with `oneshot`, and carry cookies by hand between requests.
- Cover E1–E10.
- `auth/tests/auth.rs` is in scope only in case the new `AppError` variants require a mechanical change; do not change its assertions.
- Existing test files (`http.rs`, `ready.rs`) may change only where `AppState` or `Settings` construction needs the new field.

## Edge cases

E1: Register returns 201. The `set-cookie` header contains `session=` with `HttpOnly`, `SameSite=Lax` and `Path=/`, and `csrf=` without `HttpOnly`. Neither has `Secure` in development. The body has the account with one organization whose role is `owner`.
E2: With production settings, the cookies are `__Host-session` and `__Host-csrf`, both with `Secure`.
E3: `GET /session` with the session cookie returns 200 and the account. Without the cookie, or with a garbage cookie, it returns 401 `unauthorized` as JSON.
E4: `POST /logout` with the session cookie but no `x-csrf-token` returns 403 `csrf_failed`, and the session still works. With the right token it returns 204, the cookies are cleared with `Max-Age=0`, and a later `GET /session` with the old cookie returns 401.
E5: `POST /login` with a wrong password returns 401. After 5 failures, the next attempt returns 429. A correct login before the limit returns 200 with cookies.
E6: Register with `allow_signup=false` returns 403 `signup_disabled`. A register body with a short password and a bad email returns 422 listing both fields.
E7: Register or login with `content-type: text/plain` returns 415 as a JSON error.
E8: `switch-organization` to an organization the user does not belong to returns 403. Switching to the user's own second organization returns 200, rotates the tokens so the old cookie now gets 401, and `GET /session` with the new cookie shows the new `active_organization_id`. To set this up, create the second organization and membership through `system_tx`.
E9: A test-only route using `CurrentTenant` returns 403 `no_active_organization` for a session without an active organization, and returns the tenant and role when one is active. The route is wrapped with `apply_layers` inside the test file.
E10: No response body from any auth endpoint contains the session token value.

## Deviations
None.
