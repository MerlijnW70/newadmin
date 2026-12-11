# 030c: Two-Factor Authentication with TOTP and Recovery Codes (Auth 2027 A2a)

## Overview
Users can turn on a second factor: a time-based one-time code (TOTP, RFC 6238) from an authenticator app, with 10 single-use recovery codes as the fallback.

Once 2FA is on, a correct password no longer signs you in. The server returns a short-lived **challenge**, and only a valid TOTP or recovery code turns that into a session. A trusted device (030a) does **not** skip the second factor; it only changes how lockout counting works.

**Secrets at rest.** TOTP secrets are stored encrypted with AES-256-GCM. The key is a server data key, `APP_DATA_KEY`: 32 random bytes in base64. Without it, 2FA cannot be enabled, and the reason is stated clearly. Recovery codes have 80 bits of entropy, so only their SHA-256 hash is stored.

**Next job (030d).** Step-up re-authentication for sensitive actions builds on this.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only.
- Test emails use `@example.com`, and test IPs come from the documentation ranges.
- Tests compute TOTP codes from a fixed test secret. They also check the RFC 6238 SHA-1 test vectors.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/migrations/0025_mfa.sql
backend/crates/config/Cargo.toml
backend/crates/config/src/lib.rs
backend/crates/kernel/src/error.rs
backend/crates/api/src/error_response.rs
backend/crates/api/src/session/csrf.rs
backend/crates/api/tests/contract.rs
backend/crates/auth/tests/auth.rs
backend/crates/auth/tests/password_change.rs
backend/crates/auth/tests/security.rs
backend/crates/auth/tests/throttle.rs
packages/logic/src/login.ts
packages/logic/src/form.ts
packages/logic/test/login.test.tsx
backend/crates/config/src/settings.rs
backend/crates/config/src/secrets.rs
backend/crates/config/tests/secrets.rs
backend/crates/auth/Cargo.toml
backend/crates/auth/src/lib.rs
backend/crates/auth/src/totp.rs
backend/crates/auth/src/sealed.rs
backend/crates/auth/src/mfa.rs
backend/crates/auth/src/mfa_login.rs
backend/crates/auth/src/login.rs
backend/crates/auth/src/events.rs
backend/crates/auth/src/throttle.rs
backend/crates/auth/tests/totp.rs
backend/crates/auth/tests/mfa.rs
backend/crates/auth/tests/mfa_login.rs
backend/crates/api/src/lib.rs
backend/crates/api/src/routes/mod.rs
backend/crates/api/src/routes/auth.rs
backend/crates/api/src/routes/mfa.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/support/operations.rs
backend/crates/api/tests/mfa_http.rs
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

R1: Dependencies and the data key.

**Workspace dependencies.** Add `hmac`, `sha1` and `aes-gcm`, the RustCrypto crates, at their current stable versions. Base32 is implemented in `totp.rs` (RFC 4648, no padding), not added as a crate.

**`config/src/secrets.rs`**
- `APP_DATA_KEY` is parsed as base64 into `DataKey([u8; 32])`.
- `DataKey`'s Debug output is redacted, like `SecretKey`'s.
- A value that is set but not base64, or not 32 bytes long, is a `ConfigError` at startup.
- When the key is unset, `Settings.data_key` is `None`.
- `.env.example` documents the variable, and how to generate a key.

R2: Migration `0025_mfa.sql`. All tables use the system role only, in the `login_attempts` RLS pattern.

**`user_totp`**

| Column | Definition |
|---|---|
| `user_id` | uuid PK, FK users ON DELETE CASCADE |
| `secret_sealed` | bytea NOT NULL |
| `confirmed_at` | timestamptz NULL; null means setup is pending |
| `last_step` | bigint NULL |
| `created_at` | timestamptz |

**`recovery_codes`**

| Column | Definition |
|---|---|
| `id` | uuid PK |
| `user_id` | FK users ON DELETE CASCADE |
| `code_hash` | bytea NOT NULL, unique |
| `used_at` | timestamptz NULL |

**`mfa_challenges`**

| Column | Definition |
|---|---|
| `token_hash` | bytea PK |
| `user_id` | FK users |
| `device_hash` | bytea NULL |
| `ip` | inet NULL |
| `user_agent` | text NULL, ≤ 200 |
| `attempts` | int NOT NULL DEFAULT 0 |
| `expires_at` | timestamptz NOT NULL |

**Allowed values added**
- `auth_events.kind`: `mfa_challenge_issued`, `mfa_succeeded`, `mfa_failed`, `mfa_enabled`, `mfa_disabled`, `recovery_code_used`, `recovery_codes_regenerated`.
- `login_attempts.scope`: `mfa`.

R3: TOTP (`auth/src/totp.rs`, pure).
- **Codes:** `totp(secret, step) -> u32`, using HMAC-SHA1, dynamic truncation and 6 digits.
- **Steps:** `step_at(unix_secs) = unix_secs / 30`.
- **Verification:** `verify(secret, code_text, now, last_step) -> Option<i64>` accepts exactly 6 ASCII digits, compares in constant time, and checks the steps `now-1`, `now` and `now+1`. It returns the matching step, and only when that step is **greater** than `last_step`, which prevents replay.
- **Secrets:** `generate_secret() -> [u8; 20]` uses OsRng.
- **Base32:** `base32_encode` and `base32_decode`.
- **Setup URI:** `otpauth_uri(issuer, account, secret)` builds `otpauth://totp/{issuer}:{account}?secret=…&issuer=…&algorithm=SHA1&digits=6&period=30`, percent-encoded. The issuer is the app name from the identity file.

R4: Sealing (`auth/src/sealed.rs`).
- `seal(key, user_id, plaintext) -> Vec<u8>` produces nonce (12 random bytes) followed by the ciphertext and tag, using AES-256-GCM. The AAD is the user id bytes.
- `open(key, user_id, sealed) -> Result<Vec<u8>, AppError>` returns `Internal` on a failed tag or a wrong length. A secret moved to another user's row therefore fails to open.

R5: Enrollment and management (`auth/src/mfa.rs`). Every function takes the request context and records its event.

**`start_totp(db, key, user) -> TotpSetup { secret_base32, otpauth_uri }`**
- Without a data key it returns 503 `mfa_unavailable`.
- When 2FA is already confirmed, it returns 409 `mfa_already_enabled`.
- Otherwise it replaces any pending setup with a new sealed secret.

**`confirm_totp(db, key, user, code) -> RecoveryCodes { codes: [String; 10] }`**
- Requires a pending setup, otherwise 409 `mfa_not_pending`.
- The code is verified with R3; a wrong one is 422 `code` / `mfa_code_invalid`.
- On success it sets `confirmed_at` and `last_step`, then generates 10 codes. Each code is 16 base32 characters, shown as `XXXX-XXXX-XXXX-XXXX`, and only its SHA-256 is stored.
- The codes are returned **only here**.
- Records `mfa_enabled`.

**`disable_totp(db, key, user, password, code)`**
- Needs the current password and a valid TOTP or recovery code. A wrong password is 422 `current_password` / `current_password_invalid`; a wrong code is `mfa_code_invalid`.
- Deletes `user_totp` and every recovery code.
- Records `mfa_disabled`.

**`regenerate_recovery_codes(db, key, user, code)`** needs a valid TOTP code. It replaces all codes, returns the new 10, and records `recovery_codes_regenerated`.

**`mfa_status(db, user) -> { enabled, pending, recovery_codes_left }`**

**Throttling.** Every code check is throttled with scope `mfa`, keyed per user: 5 failures per 15 minutes, then 429.

R6: Login with a second factor (`auth/src/login.rs`, `auth/src/mfa_login.rs`).

`login` keeps every 030a step up to and including password verification. Then:

**When the user has confirmed TOTP**
- Create **no session** and issue no device.
- Clear the password throttle key as on success.
- Insert an `mfa_challenges` row: a random token, a 5-minute expiry, and the context and device hash.
- Record `mfa_challenge_issued`.
- `login` returns `LoginOutcome::MfaRequired { challenge: Token }`. Otherwise it returns `LoginOutcome::SignedIn(LoginResult)`.

**`complete_mfa(db, key, challenge, code, ctx) -> LoginResult`**

| Case | Response |
|---|---|
| Unknown or expired challenge | 401 |
| `attempts` ≥ 5 | 401, and the challenge is deleted |
| Throttle scope `mfa` blocked | 429 |
| Wrong code | 401 `mfa_code_invalid`; `attempts` + 1, a throttle failure, and `mfa_failed` |

**The code** is a TOTP code (R3, which updates `last_step`), or an unused recovery code. Input is normalized to upper case with dashes and spaces removed. A recovery code is marked used and records `recovery_code_used`.

**On success, in one transaction**
- Delete the challenge.
- Issue a device when no valid one was presented.
- Create the session with the 030b metadata.
- Record `mfa_succeeded` and `login_succeeded`.

R7: HTTP.

**Login (`routes/auth.rs`)**
- `POST /api/v1/auth/login` returns 200 `IssuedBody` as today, **or** 202 `MfaChallengeBody { challenge }`, with no cookies set. Both are in the contract.
- `POST /api/v1/auth/login/mfa`, with body `{ challenge, code }`, returns 200 `IssuedBody` with the cookies, the same as a normal login.

**Management (`routes/mfa.rs`)** uses `CurrentUser`, and every write needs CSRF.

| Method and path | Response |
|---|---|
| `GET /api/v1/account/mfa` | status |
| `POST /api/v1/account/mfa/totp` | `TotpSetup` |
| `POST /api/v1/account/mfa/totp/confirm` | `RecoveryCodes` |
| `POST /api/v1/account/mfa/totp/disable` | 204 |
| `POST /api/v1/account/mfa/recovery-codes` | `RecoveryCodes` |

The contract is regenerated with 6 more operations.

R7b: Supporting changes (q1 to q5).
- `kernel::AppError` gains `Unauthenticated { code }` (401) and `ServiceUnavailable { code }` (503), each with a public message in `error_response.rs`.
- `config` uses base64. `auth` depends on `config` for `DataKey`. `start_totp` takes the identity app name as the issuer.
- `/api/v1/auth/login/mfa` is CSRF-exempt, as login is. The contract test lists it as a public path.
- `auth::login` returns `LoginOutcome`. `LoginOutcome::signed_in()` gives the session result, or `Unauthenticated { code: "mfa_required" }`. The existing auth tests change mechanically to use it.
- In the web logic package, a 202 login result raises `mfa_required`. It never signs the user in silently. `form.ts` maps `mfa_required` to the message `error.mfa_required`, which tells the user that this account uses two-step verification.

R8: i18n. Add NL and EN keys for `error.mfa_required`, `error.mfa_unavailable`, `error.mfa_already_enabled`, `error.mfa_not_pending` and `error.mfa_code_invalid`.

R9: Tests.

| File | Covers |
|---|---|
| `auth/tests/totp.rs` | the RFC 6238 SHA-1 vectors (8-digit vectors reduced mod 10^6, plus the 6-digit form); the skew window; replay; base32 round trips; URI encoding |
| `config/tests/secrets.rs` | a valid key, bad base64, a wrong length, unset, and redacted Debug |
| `auth/tests/mfa.rs` | every R5 rule; the sealing AAD; E3 |
| `auth/tests/mfa_login.rs` | E1, E2, E4 and E5 |
| `api/tests/mfa_http.rs` | the full flow over HTTP (setup, confirm, logout, login 202, mfa 200), plus 401, 403 CSRF, 409, 422, 429 and 503 without a key |

## Edge cases

E1: The password alone is not enough. With TOTP on, a correct password gives 202 and no session cookie. Reusing the challenge after a successful `complete_mfa` gives 401.

E2: Replay. A TOTP code that has already been used at step N is refused when used again at step N, even within the window.

E3: Disabled without a key. When `data_key` is `None`, `start_totp` returns 503 `mfa_unavailable`. Users who already have TOTP cannot complete a login, which fails with a clear 503 `mfa_unavailable`; they are never let in silently.

E4: Recovery code. A recovery code completes a login once. The second use fails. `mfa_status.recovery_codes_left` drops from 10 to 9.

E5: Brute force.
- Five wrong codes on one challenge delete it; a sixth attempt gets 401 even with the right code.
- Wrong codes spread over fresh challenges hit the `mfa` user scope and give 429.

## Deviations
None.
