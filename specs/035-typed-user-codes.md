# 035: User-facing codes become a type, so the text check is complete by construction

## Overview
Job 110 (032) added a gate test that requires NL and EN text for every error code. Its scanner has to guess codes from many source patterns, and it **cannot** see codes that travel through a `Vec<&'static str>`: inbox checks, extraction failures, importer number and date errors, and delivery failures. A plain string type carries tool names, scopes, field names and codes alike, so no scanner can tell them apart.

Structural fix: one kernel type for every **user-facing code**, `kernel::Code`. It can only be made by a `const fn` constructor from a string literal. Every place that produces such a code (AppError, FieldError, checks, failures, import errors and delivery error codes) uses `Code`. The i18n scanner then only has to collect `Code::new("...")` literals, which is complete by construction because the type system admits no other way in.

There is no behaviour change. The JSON and the database keep plain strings.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Never squeeze code to fit a size limit.

```lightjob-scope
backend/crates/**
packages/i18n/test/**
packages/i18n/src/messages/**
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

R1: `kernel::Code`, in a new `kernel/src/code.rs`, re-exported from the kernel.
- It wraps a private `&'static str`: `pub struct Code(&'static str)`, deriving `Debug, Clone, Copy, PartialEq, Eq, Hash`.
- `pub const fn new(code: &'static str) -> Code`. In const context it checks that the code is lowercase snake_case, `[a-z][a-z0-9_]*`, and fails compilation otherwise. A non-const call to `new` with a bad value is a programming error, caught by a unit test over all registered codes (R5).
- `as_str()`, `Display` and `Serialize` (as a plain string). It is compared by value, and `impl PartialEq<&str> for Code` keeps tests readable.
- There is **no** `From<String>` and no other constructor.

R2: Producers use `Code`.
- `AppError` variants with a code and `FieldError.code` take `Code`, and `AppError::code()` returns `Code`. The fixed variants (`not_found`, `unauthorized` and so on) return `Code` consts.
- Validation spec tuples, `field_error` helpers, `ImportError::new` and similar helpers take `Code`.
- `inbox::check` returns `Vec<Code>`. Extraction failures, importer `number_errors`, `date_errors` and `source_amounts` errors, and the mail and Peppol delivery failure codes use `Code`.
- Every code is declared once as `pub const NAME: Code = Code::new("name");` in the crate that owns it, and reused from there.

R3: Strings stay at the boundaries.
- **The database:** columns stay `text`. Writing binds `code.as_str()`. Reading stored codes back yields `String`, because stored rows are data, not producers.
- **The API:** JSON bodies are byte-identical to today. The contract (`openapi.json`) must not change, and the R5 contract test proves it.
- **Non-codes:** tool names, scopes, grant types, outbox topic names, field names and MIME types stay `&'static str` or `String`. They are not codes.

R4: The scanner (`packages/i18n/test/support/rust-codes.ts`).
- It collects the string literal of every `Code::new("...")` in `backend/crates/*/src/**/*.rs`, outside `#[cfg(test)]`. All other pattern guessing is removed.
- The R2 cross-check from 032 stays: every code that backend tests assert must be in the set. The coverage check stays too: NL and EN for every code, minus the internal list.
- Update the scanner's unit tests and fixtures.
- The codes that 032 could not see (inbox checks, extraction failures, importer number and date errors, delivery failures) are now in the set. Add any texts that are still missing.

R5: Tests.
- `kernel` unit tests for `Code`: the const validation (a `compile_fail` doctest is acceptable for the bad case), `Display`, `Serialize` and equality with `&str`.
- A workspace test asserts that no two `Code` consts in different crates hold the same string with different meanings. A code used in two crates is declared once and imported; list any intentional shared codes.
- The existing API contract test passes with `contract/openapi.json` unchanged. The diff in this job must not touch that file.
- All existing tests pass. Tests may change only to compare against `Code` consts or `.as_str()`.

## Owner decisions (v2)

D1: `Code::new` validates with a const `assert!`. A workspace test checks that every `Code::new("...")` outside `#[cfg(test)]` sits in a `pub const NAME: Code = Code::new("lit");` item. A runtime bad value is covered by a `#[should_panic]` unit test, and no doctest is needed.

D2: A code used by more than one crate is declared once, in `kernel/src/codes.rs`. A code owned by one crate is a `pub const` in that crate, either where it is today or in `<crate>/src/codes.rs`. The workspace test requires each string to appear in exactly one `Code::new`.

D3: The Peppol unroutable reasons and the outbox `HandlerError` payload codes become `Code` consts, turned into strings at the storage boundary, and get NL and EN texts.

D4: Codes newly visible from delivery failures, checks and the importer get NL and EN texts, not entries on the internal list.

D5: The Rompslomp xlsx `missing_column:<header>` field codes. `FieldError` gets `detail: Option<&'static str>`, serialized as `code` or `code:detail`. Only `missing_column` is a `Code` with texts; the header stays data. The bodies stay byte-identical.

## Edge cases

E1: `AppError::Internal(String)` keeps its message type; its code is the `Code` const `internal`.

E2: A code built dynamically today (`format!` or concatenation), if any exists, must become an enumerated set of consts. Report every such case in the notes.

## Deviations
None.
