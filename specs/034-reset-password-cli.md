# 034: `server reset-password` admin command

## Overview
When an owner is locked out and outbound mail is not configured, or the mail does not arrive, nothing on the server can help them today. This job adds a command for the server operator:

```
server reset-password <email>
```

It **does not take or print a password**. A password on the command line would end up in shell history and in the process list. Instead it creates a normal one-time **password-reset token**, with the same purpose, TTL and storage as the mailed reset, and prints the reset **link** on stdout. The operator passes the link to the user through a channel they trust. The user then sets a new password through the existing `confirm_reset` flow, which already ends all sessions and trusted devices.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional data only.
- Never squeeze code to fit a size limit.

```lightjob-scope
backend/migrations/0046_admin_reset_event.sql
backend/crates/auth/src/password_reset.rs
backend/crates/auth/src/events.rs
backend/crates/auth/src/lib.rs
backend/crates/auth/tests/admin_reset.rs
backend/crates/server/src/main.rs
backend/crates/server/Cargo.toml
backend/Cargo.lock
backend/crates/server/src/admin.rs
packages/i18n/src/messages/en.ts
packages/i18n/src/messages/nl.ts
docs/operations.md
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

R1: `auth::issue_admin_reset(db, email, origin) -> Result<AdminReset, AppError>` in `password_reset.rs`.
1. It normalizes the address. An unknown or inactive account gives a distinct error, `account_not_found`. The operator is trusted, so enumeration does not apply here.
2. It drops any unused reset tokens of that user, then stores a new one with `Purpose::PasswordReset` and `RESET_TTL`, the same helpers `queue_reset` uses. **No mail** is queued.
3. It records the auth event `password_reset_issued_by_admin` for that user, with no IP; the context marks it as the server CLI. Migration `0046` widens the `auth_events` kind CHECK, and the event gets NL and EN security-log labels in i18n.
4. It returns `AdminReset { link, expires_at }`. The link is built with the same `reset_link` function as the mail.
5. **Throttling:** none. This is an operator action and is not counted on the user's reset throttle.

R2: The CLI (`server/src/admin.rs`, dispatched in `main.rs` like `openapi` and `eval`).

| Case | Behaviour | Exit code |
|---|---|---|
| `server reset-password <email>` | loads the normal settings (database URL, public origin), connects, runs R1, prints the link and its expiry (UTC, ISO 8601) on stdout | 0 |
| no email, or extra arguments | a usage message on stderr | 2 |
| unknown account | `no account for that address` on stderr | 1 |
| any other error | its message on stderr, never a stack trace | 1 |

- The command never reads a password, never prints a password and never logs the link through `tracing`; it goes to stdout only.
- It does not run migrations.

R3: Tests (`auth/tests/admin_reset.rs`, plus unit tests in `admin.rs`):
- a token is stored and no mail is queued;
- the printed link's token works with `confirm_reset`: the new password is set, and sessions and trusted devices are removed;
- a second issue invalidates the first link;
- the event is recorded;
- an unknown address gives `account_not_found`, and an archived or inactive user as well;
- the user's reset throttle is untouched;
- the CLI argument parsing and exit codes, without a database.

R4: `docs/operations.md` gets a short "Locked-out user" section: the command, what it prints, that the link expires after the reset TTL, that it ends all of the user's sessions once used, and that it should be passed on through a trusted channel. Create the file if it does not exist.

## Edge cases

E1: An address with different case or whitespace resolves to the same account.

E2: A user with MFA. The reset does not remove MFA; the next sign-in still asks for the second factor. The docs state this.

## Deviations
None.
