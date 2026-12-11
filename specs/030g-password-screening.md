# 030g: Password Screening (Auth 2027 A5)

## Overview
NIST SP 800-63B says a new password must be checked against passwords known to be compromised or commonly used, and against context-specific words. Composition rules such as "one capital and one digit" are not wanted. This job adds that screening, **entirely on the server**: no password and no hash prefix ever leaves it.

| Check | When | Result |
|---|---|---|
| **Context** | sign-up and password change | 422 `password_context` when the password contains the user's email name, display name, organization name or the app name |
| **Pattern** | sign-up and password change | 422 `password_pattern` for one repeated character or a sequential run such as `123456789012` or `abcdefghijkl` |
| **Breached** | sign-up and password change, when a list is configured | 422 `password_breached` |
| **Breached at login** | after the password is verified, when a list is configured | the sign-in proceeds. The account is marked, and the session reports `password_change_required: true` until the password is changed |

**Breach list.** The breach list is the operator's own copy of the Have I Been Pwned "Pwned Passwords" SHA-1 list, as produced by the official downloader (`PwnedPasswordsDownloader`). The file is plain text with one `HEX40:COUNT` line per hash, sorted by hash ascending.

The server never loads the file into memory. It does a **binary search over byte offsets**, using a few positioned reads per lookup, so the full list (tens of GB) works on modest hardware. `APP_BREACHED_PASSWORDS_FILE` names the file. Without it, only the context and pattern checks run.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only: `@example.com` emails and documentation IPs.
- Tests never download anything. They write their own small list files to a temp directory.

```lightjob-scope
backend/migrations/0028_password_screening.sql
backend/crates/config/src/lib.rs
backend/crates/config/src/settings.rs
backend/crates/config/src/breach.rs
backend/crates/config/tests/breach.rs
backend/crates/auth/Cargo.toml
backend/crates/auth/src/lib.rs
backend/crates/auth/src/breach.rs
backend/crates/auth/src/screening.rs
backend/crates/auth/src/password.rs
backend/crates/auth/src/signup.rs
backend/crates/auth/src/password_change.rs
backend/crates/auth/src/login.rs
backend/crates/auth/src/events.rs
backend/crates/auth/tests/breach.rs
backend/crates/auth/tests/screening.rs
backend/crates/auth/tests/auth.rs
backend/crates/auth/tests/device.rs
backend/crates/auth/tests/mfa.rs
backend/crates/auth/tests/mfa_login.rs
backend/crates/auth/tests/passkey.rs
backend/crates/auth/tests/passkey_login.rs
backend/crates/auth/tests/passkey_reauth.rs
backend/crates/auth/tests/password_change.rs
backend/crates/auth/tests/reauth.rs
backend/crates/auth/tests/security.rs
backend/crates/auth/tests/throttle.rs
backend/crates/auth/tests/signup.rs
backend/crates/api/tests/auth_http.rs
backend/crates/api/tests/support/auth_client.rs
backend/crates/api/src/lib.rs
backend/crates/api/src/routes/auth.rs
backend/crates/api/src/routes/security.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/screening_http.rs
backend/crates/server/src/main.rs
contract/openapi.json
packages/api-client/src/generated/schema.d.ts
packages/i18n/src/messages/en.ts
packages/i18n/src/messages/nl.ts
.env.example
```

```lightjob-gate
docker compose -f infra/docker-compose.yml up -d --wait
cargo fmt --manifest-path backend/Cargo.toml --all -- --check
cargo clippy --manifest-path backend/Cargo.toml --workspace --all-targets --locked -- -D warnings
cargo test --manifest-path backend/Cargo.toml --workspace --locked
pnpm install --frozen-lockfile
pnpm -r run typecheck
pnpm --filter @app/web run build
pnpm -r run test
node tools/check-file-size.mjs
```

## Requirements

R1: Configuration (`config/src/breach.rs`).
- `APP_BREACHED_PASSWORDS_FILE` is optional. When set, it must be a non-empty path, and it becomes `Settings.breached_passwords: Option<PathBuf>`.
- Whether the file exists and is valid is checked at server start (R2/R7), not in `config`.
- `.env.example` documents the variable: what the file is, that the official HIBP downloader produces it in SHA-1 order, and that leaving it empty disables only the breach check.

R2: Breach list (`auth/src/breach.rs`).
- **`BreachList::open(path)`** validates the file:
  - it is not empty;
  - its first and last lines parse as 40 hex characters, optionally followed by `:` and a decimal count;
  - the first hash is not greater than the last.

  On any other state it returns a descriptive error.
- **`contains(&self, password) -> Result<bool, AppError>`** computes the uppercase hex SHA-1 of the password in memory and binary-searches the file by byte offset:
  - Seek to the midpoint, skip to the next line start, compare the hash, and narrow the range.
  - Hash comparison is case-insensitive.
  - It accepts `\n` and `\r\n` line endings, and lines with or without a count.
  - It opens its own read handle per lookup, so concurrent lookups are safe.
  - It runs on a blocking thread from async callers.
- The password and its hash are never logged.

R3: Screening (`auth/src/screening.rs`).

**`PasswordPolicy { app_name: String, breached: Option<Arc<BreachList>> }`**
- `PasswordPolicy::new(app_name, breached)` constructs it.
- `Default` gives an empty app name and no list.

**`screen(&self, password, context: &PasswordContext) -> Result<Option<FieldError>, AppError>`**
- `PasswordContext` holds the email, the display name and the organization names.
- Checks run in this order: length (the existing rule), pattern, context, then breached. The first failure is returned as a field error on `password`.

**Pattern.** The whole password, case-insensitive, is either one repeated character or a strictly ascending or descending run of consecutive digits or letters.

**Context.** The lowercased password contains any context word. Context words are:
- the email local part and its alphanumeric pieces;
- the pieces of the display name and organization names;
- the app name.

All of them are lowercased. Only pieces of at least 4 characters count. The app name counts as one whole word and is not split. `APP_BREACHED_PASSWORDS_FILE` set to blank means unset. `api` re-exports `BreachList` and `PasswordPolicy` for the server.

R4: Use in flows.
- **Sign-up:** `signup` takes `&PasswordPolicy` and screens with the sign-up input as its context. All field errors are still collected together, as today.
- **Password change:** `change_password` takes `&PasswordPolicy` and screens the new password. Its context is the user's email, the user's display name and the names of the organizations the user belongs to.
- **Callers:** existing callers in the listed test files pass `&PasswordPolicy::default()`. No other test changes, except one move: `auth/tests/auth.rs` would exceed 500 lines, so its sign-up edge-case tests (e4–e6) move unchanged into the new `auth/tests/signup.rs`.

R5: Breached at login.
- Migration `0028_password_screening.sql` adds `users.password_compromised_at timestamptz NULL`, and adds `password_breach_detected` to `auth_events.kind`.
- After the password is verified in the login flow (signed in, or the 202 MFA challenge), the API layer checks the list when one is configured.
- When the password is on the list, `auth::mark_password_compromised(db, user, ctx)` sets `password_compromised_at` if it is null, and records `password_breach_detected`. It records only once per null-to-set transition.
- A successful `change_password` clears the flag.
- `GET /api/v1/auth/session` and the login and register responses (`SessionBody`, `IssuedBody`) gain `password_change_required: bool`.
- Sign-in is never refused because of this flag.
- `LoginOutcome::MfaRequired` carries the verified `user: UserId`, so the API layer can mark the account at the 202 challenge. Existing pattern matches on it gain `..`.
- The exact-body assertions in `api/tests/auth_http.rs` gain `"password_change_required": false`, as a normal formatted line of each `json!` literal. `auth_http.rs` is at the 500-line limit, so make room structurally, not by packing lines: move its shared constants and helpers (from `state` through `attempts`) unchanged into `api/tests/support/auth_client.rs`, included with `#[path]` as `support/operations.rs` already is. The test functions themselves do not change, except for the added field.

R6: HTTP. The register and password-change routes pass the state's policy. Their 422 bodies carry the new field codes. The contract and the api-client are regenerated. No operations are added.

R7: Wiring.
- `AppState` gets `password_policy: Arc<PasswordPolicy>`, with a `with_password_policy` builder.
- `AppState::new` uses the identity app name with no list.
- `server` opens the list at startup when it is configured. An invalid file is a startup error that names the path. The server logs that the list is active, with the file size.

R8: i18n. Add NL and EN for `error.password_context`, `error.password_pattern` and `error.password_breached`. The texts tell the user what to do, for example "Kies een wachtwoord dat niet in bekende datalekken voorkomt".

R9: Tests.

| File | Covers |
|---|---|
| `auth/tests/breach.rs` | the first, last and middle entries are found; an absent hash before the first, after the last and between entries is not found; `\r\n` and `\n` files; lines without counts; lowercase hex; a 10,000-entry generated file; every `open` error in R2 |
| `auth/tests/screening.rs` | every R3 rule; the order of the checks; that pieces under 4 characters do not count |
| `api/tests/screening_http.rs` | register 422 for each code; password change 422; E1–E4 |
| `config/tests/breach.rs` | R1 |

## Edge cases

E1: Breached sign-up. A password on the configured list gives 422 `password_breached`, and no user, organization or session is created.

E2: Breached login. A user whose existing password is on the list signs in successfully. `password_change_required` is true in the issued body and in the session, and one `password_breach_detected` event is recorded. A second sign-in records no second event. After a password change, the flag is false.

E3: No list configured. A password that would be on the list is accepted if it passes the length, pattern and context checks. Login never marks the account.

E4: Nothing leaves the server. Screening reads only the local file. The `auth` crate gains no HTTP or network dependency; only a SHA-1 implementation (`sha1` from RustCrypto) is added. A test calls `screen` and `contains` with the list in a temp directory and checks the result offline.

## Deviations
None.
