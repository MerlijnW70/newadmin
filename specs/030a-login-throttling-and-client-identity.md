# 030a: Login Throttling, Device Cookies and Client Identity (Auth 2027 A1a)

## Overview
Two real weaknesses in the 004 login flow, and two missing foundations. All are fixed at the root, with no quick fixes.

1. **Account lockout by a stranger.** Today 5 failures per email in 15 minutes block that email for **everyone**, so anyone who knows an address can lock its owner out indefinitely. The fix is the OWASP **device cookie** design:
   - After a successful login, the browser gets a long-lived, random device token. The server stores only its hash.
   - A login that presents a valid device token for that account is throttled **per device**, not per email. Failures from strangers can no longer lock out a known device.
   - Logins without a device token are throttled per email and IP pair, per IP, and globally per email. The global limit is high: it stops distributed guessing, but not the owner on a known device.
2. **The wrong client IP behind a proxy.** Every request behind a reverse proxy shows the proxy's IP, so the per-IP limit would hit all users at once. A **trusted-proxy** setting fixes this: `X-Forwarded-For` is honoured only when the peer is a configured proxy, and then the right-most address that is not a trusted proxy is used.
3. **Argon2 parameter upgrades.** When the stored hash uses parameters other than the current ones, it is rehashed after a successful login.
4. **A security event log.** Every auth outcome is recorded in `auth_events`, kept for 180 days. 030b shows it to the user.

Out of scope, each with its own job: a sign-up that reveals no existing emails, which needs mail-based verification (A4); password change and the session overview (030b); 2FA (A2); passkeys (A3).

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only.
- Test IPs come only from the documentation ranges `192.0.2.0/24`, `198.51.100.0/24`, `203.0.113.0/24` and `2001:db8::/32`. Test emails use `example.com`.

```lightjob-scope
backend/Cargo.lock
backend/migrations/0023_auth_hardening.sql
backend/crates/config/src/lib.rs
backend/crates/config/src/settings.rs
backend/crates/config/src/network.rs
backend/crates/config/tests/network.rs
backend/crates/auth/src/lib.rs
backend/crates/auth/src/login.rs
backend/crates/auth/src/throttle.rs
backend/crates/auth/src/device.rs
backend/crates/auth/src/events.rs
backend/crates/auth/src/password.rs
backend/crates/auth/tests/auth.rs
backend/crates/auth/tests/throttle.rs
backend/crates/auth/tests/device.rs
backend/crates/api/src/routes/auth.rs
backend/crates/api/src/client.rs
backend/crates/api/src/lib.rs
backend/crates/api/src/session/cookies.rs
backend/crates/api/tests/auth_http.rs
backend/crates/api/tests/login_throttle_http.rs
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

R1: Migration `0023_auth_hardening.sql`.

**`trusted_devices`**

| Column | Definition |
|---|---|
| `token_hash` | bytea PK, 32 bytes |
| `user_id` | FK users ON DELETE CASCADE |
| `created_at` | timestamptz |
| `last_used_at` | timestamptz |
| `expires_at` | timestamptz |

An index on `(user_id)`.

**`login_attempts`** gains `scope text NOT NULL DEFAULT 'legacy'`, CHECK in `legacy`, `email_ip`, `ip`, `email`, `device`. The existing index is replaced by `(scope, key_hash, attempted_at)`.

**`auth_events`**

| Column | Definition |
|---|---|
| `id` | bigserial PK |
| `user_id` | uuid NULL, FK ON DELETE CASCADE |
| `kind` | text NOT NULL, CHECK in `login_succeeded`, `login_failed`, `login_throttled`, `logout`, `device_trusted`, `password_rehashed` |
| `ip` | inet NULL |
| `user_agent` | text NULL, ≤ 200 characters |
| `device` | bool NOT NULL, default false: whether a valid device token was presented |
| `created_at` | timestamptz |

An index on `(user_id, created_at DESC)`.

All three tables follow the RLS and grant pattern of `login_attempts` (system role only).

R2: Settings (`config/src/network.rs`).

**`APP_TRUSTED_PROXIES`**
- A comma-separated list of IPs or CIDRs, IPv4 and IPv6, parsed into `TrustedProxies`.
- Empty or unset means no proxies are trusted.
- An invalid entry is a `ConfigError::InvalidVar` that names the entry.

**`client_ip(peer, x_forwarded_for: Option<&str>, trusted) -> IpAddr`**
- If the peer is not trusted, return the peer.
- Otherwise walk `X-Forwarded-For` from right to left, skipping trusted addresses. Return the first untrusted, valid address.
- If there is none, return the left-most valid address, or the peer when the header is absent or invalid.
- An entry with a port, or an IPv6 entry in brackets, is parsed correctly. Garbage entries are skipped.

**Wiring.** `Settings` gains `trusted_proxies`, and `.env.example` documents the variable. The existing settings tests keep passing; settings that a test builds in code get an empty list.

R3: Device tokens (`auth/src/device.rs`).
- **`issue_device(conn, user) -> Token`** inserts a row with a 365-day expiry. After a successful login with no valid device token for that user, a new device is issued. A user keeps at most 20 devices; the least recently used are deleted beyond that.
- **`check_device(conn, token, email) -> Option<UserId>`** returns the user only when the token exists, has not expired, and belongs to the active user with that email. It also updates `last_used_at`.
- **The cookie** is `__Host-device` in production and `device` in development: `HttpOnly; Secure (prod); SameSite=Strict; Path=/; Max-Age=31536000`, in `session/cookies.rs`. It is **never cleared** at logout.

R4: Throttling (`auth/src/throttle.rs`). The window is 15 minutes for every limit.

| Request | Limits checked |
|---|---|
| With a valid device token for the email | `device` ≤ 10 failures per device token |
| Without one | `email_ip` ≤ 5 per email and IP pair; `ip` ≤ 50 per IP; `email` ≤ 100 per email |

**Rules**
- A failure records only the scopes that apply to that request. A success clears the `email_ip` key, or the `device` key when one was presented.
- **The device path never reads the `email` or `ip` counters.**
- A blocked request returns `RateLimited`, exactly as today, and is recorded as `login_throttled`.
- **The password is never verified while a request is blocked.**
- The key hashing keeps its prefixes, with the scope name in the key.
- The `legacy` scope rows are ignored, and the prune deletes them.

R5: Login flow (`auth/src/login.rs`).

`login(db, LoginInput { email, password, ip: IpAddr, user_agent: Option<String>, device: Option<Token> }) -> LoginResult`. `LoginResult` gains `device: Option<Token>`, the newly issued device token, if one was issued.

Order:
1. Check the device.
2. Check the throttle for that path.
3. Find the account, using the dummy hash when there is none, as today.
4. Verify.
5. On failure: record the failure and the `login_failed` event (`user_id` when known), then return `Unauthorized`.
6. On success:
   - clear the key;
   - rehash when needed (R6);
   - issue a device when none was valid (`device_trusted`);
   - create the session;
   - record `login_succeeded`.

Logout records `logout`. The user agent is cut to 200 characters on a character boundary.

R6: Rehash (`password.rs`). `needs_rehash(stored) -> bool` is true when the algorithm, version, memory, iterations or parallelism differ from the current constants. A successful login with `needs_rehash` stores a new hash in the same transaction as the event `password_rehashed`. An unparseable stored hash stays an internal error, as today.

R7: HTTP (`routes/auth.rs`, `api/src/client.rs`).
- The client IP comes from `client.rs`, using R2 with `ConnectInfo` and the `X-Forwarded-For` header. It replaces the current `client_ip`.
- Login reads the device cookie and the `User-Agent`, and sets the device cookie when one is issued.
- The response bodies and status codes do not change: 200, 401 and 429.

R8: Retention. `auth::events::prune(db)` deletes events older than 180 days and expired devices. It runs where the session prune runs today; if no scheduler exists, at login, at most once per hour per process, guarded by an atomic timestamp.

R9: Tests.

| File | Covers |
|---|---|
| `config/tests/network.rs` | every R2 rule, with IPv4, IPv6, ports, brackets, garbage, a chain of 2 proxies, and an untrusted peer |
| `auth/tests/throttle.rs` | every R4 limit, plus E1, E2 and E3 |
| `auth/tests/device.rs` | issue, check, expiry, another user, a disabled user, and the cap of 20 |
| `auth/tests/auth.rs` | rehash (a stored hash with lower parameters is upgraded, and the next login doesn't rehash again), and the events per outcome |
| `api/tests/login_throttle_http.rs` | E4 and E5 through HTTP, with the cookie attributes |

`api/tests/auth_http.rs` and `auth/tests/auth.rs` may change only where the login signature or the cookie set changed.

## Edge cases

E1: A stranger cannot lock out the owner.
- From IP A with no device token, 200 failures for `owner@example.com` hit `email_ip`, and then the `email` limit; later requests return 429.
- The owner, from IP B **with** a valid device token, still logs in at once with the right password.

E2: Distributed guessing. Failures for one email from 100 different IPs without a device token hit the `email` limit of 100. The 101st returns 429, even from a new IP.

E3: Device guessing. 10 failures with a valid device token return 429 for that device only. The same user without the device, from a clean IP, is not blocked by those failures.

E4: Proxy.
- With `APP_TRUSTED_PROXIES=198.51.100.1`, a peer `198.51.100.1` and `X-Forwarded-For: 203.0.113.9, 198.51.100.1`, the throttle key uses `203.0.113.9`.
- With no trusted proxies, the same header is ignored and the peer is used.

E5: Cookie lifecycle. A first login sets the device cookie, and logout keeps it. A second login with that cookie issues no new device and records `device: true` in its event.

## Deviations
None.
