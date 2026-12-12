# 032: Every error code has NL and EN text, enforced by the gate

## Overview
The owner rule is that every user-facing code has NL and EN i18n keys. The `error.*` keys exist for auth, MFA, passkeys, idempotency, agents, OAuth and Peppol. They are missing for most document, invoicing, payment, bank, import, inbox, proposal and validation codes; job 107 found `client_archived` without text. Roughly 120 codes are missing.

This job does three things:
1. It builds a **code catalogue check** in the i18n package's test suite, which already runs in the gate (`pnpm -r run test`). The check scans the Rust sources for every code the API can return and fails when `error.<code>` is missing in `nl` or `en`.
2. It **cross-checks the scanner** against the codes the backend tests actually assert, so the scanner cannot quietly miss a construction form.
3. It **writes the missing texts**: clear, short, actionable for the user, NL and EN.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No comments.
- Never squeeze code to fit a size limit.

```lightjob-scope
packages/i18n/test/error-codes.test.ts
packages/i18n/test/support/rust-codes.ts
packages/i18n/test/support/rust-codes.test.ts
packages/i18n/test/fixtures/**
packages/i18n/src/messages/en.ts
packages/i18n/src/messages/nl.ts
packages/i18n/src/messages/**
packages/i18n/src/index.ts
packages/i18n/src/registry.ts
packages/i18n/test/i18n.test.ts
packages/i18n/test/keys.test-d.ts
tools/error-codes-internal.txt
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

R1: The scanner (`test/support/rust-codes.ts`) reads `backend/crates/*/src/**/*.rs`, skipping `#[cfg(test)]` modules, and returns the set of error codes.
- It covers every form in which the codebase sets a code: `AppError` variants with `code:`, `FieldError { code, .. }` struct literals, validation spec tuples such as `("client_id", "client_archived", "Client is archived")`, helper functions that take a code, and `const NAME: &str = "..."` constants used in those places.
- Survey the codebase first and list each construction form you found, with an example, in the notes.
- A code given as a constant resolves to the constant's literal.
- A string that is not used as an error code, such as a status, a tool name or a header, must not be reported.

R2: Cross-check (`error-codes.test.ts`).
- Collect the codes the backend tests assert, from `backend/crates/*/tests/**/*.rs`: the second argument of `.fails(<status>, "<code>")`, and `"code": "<code>"` inside JSON error bodies (`"error"` objects and field errors).
- Every asserted code must be in the R1 set. The test fails, naming the code, when the scanner misses one.

R3: Coverage (`error-codes.test.ts`).
- Every code in the R1 set has `error.<code>` in **both** `en` and `nl`, unless it is listed in `tools/error-codes-internal.txt`.
- That file has one code per line, each followed by ` # <reason>`, for codes that never reach a user. Examples: probe codes from tests, and codes only an MCP client or agent sees, if their texts would never be shown in a UI.
- An entry without a reason fails the test, and so does an entry that the scanner no longer finds (a stale entry).

R4: Texts. Write every missing `error.*` key in `en.ts` and `nl.ts`.
- **NL:** informal "je", with Dutch bookkeeping terms (factuur, offerte, creditnota, btw, KvK).
- **EN:** plain English.
- Each text says what is wrong and, where possible, what to do next.
- No internal jargon (no "RLS", "tenant", "outbox"). Numbers that come from limits, such as the 20 tiers or the 4 decimals, must match the backend constants.
- If the message files would pass 500 lines, split them by domain under `src/messages/` (for example `en/errors.ts`), keeping the public API (`index.ts` and `registry.ts` exports and the key types) unchanged for callers.

R5: Unit tests for the scanner (`test/support/rust-codes.test.ts`), with small fixture `.rs` files under `test/fixtures/`. Cover: each construction form; constant resolution; `#[cfg(test)]` modules skipped; non-code strings ignored.

## Edge cases

E1: A code that appears both as a top-level `error.code` and as a field-error code gets one key, `error.<code>`.

E2: A dotted or unusual code, if one exists, is either listed internal with a reason or given a key exactly as named. Report which.

## Deviations
None.
