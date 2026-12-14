# 059: The workspace lints enforce the rules that are still only conventions

## Overview
The workspace denies `unwrap`, `expect`, `panic`, `todo` and unsafe code. Four kinds of silent failure are still allowed by the tools and only kept out by review:
- out-of-bounds indexing and slicing (`v[i]`, `s[a..b]`), which panic;
- truncating or sign-changing `as` casts, which silently change a number;
- `let _ = …` on a `Result` or a future, which drops an error or never runs the future;
- `unreachable!` and `unimplemented!`, which panic.

One such drop exists today: `server/src/main.rs` discards the error of installing the Ctrl-C handler. If installing fails, the server starts a graceful shutdown at once, with no log line.

Structural fix: the workspace lints deny these, every existing occurrence is rewritten to a checked form, and the Ctrl-C handler failure is logged and does not stop the server.

Not in this job: lints beyond those listed, behaviour changes other than the shutdown fix, and `#[allow]` attributes (none may be added; fix the code instead).

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines. Move inline tests to a sibling `*_tests.rs` file where a file would otherwise pass the limit.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name in code, tests, commits or notes.
- Fictional test data only.

```lightjob-scope
backend/Cargo.toml
backend/clippy.toml
backend/crates/**
```

```lightjob-gate
docker compose -f infra/docker-compose.yml up -d --wait
cargo fmt --manifest-path backend/Cargo.toml --all -- --check
cargo clippy --manifest-path backend/Cargo.toml --workspace --all-targets --locked -- -D warnings
cargo test --manifest-path backend/Cargo.toml --workspace --locked
node tools/check-file-size.mjs
```

## Requirements

R1: Lints (`backend/Cargo.toml`, `[workspace.lints.clippy]`), all `deny`:
- `indexing_slicing`, `string_slice`;
- `cast_possible_truncation`, `cast_sign_loss`, `cast_possible_wrap`;
- `let_underscore_must_use`, `let_underscore_future`;
- `unreachable`, `unimplemented`.
Every crate already opts in with `[lints] workspace = true`; a crate that does not is made to.

R2: Tests. `backend/clippy.toml` gets `allow-indexing-slicing-in-tests = true` and `allow-panic-in-tests = true`, so test code may index and use `panic!` with a message. `unreachable!()` in tests becomes `panic!` with a message that says what was expected.

R3: Production code. Each occurrence is rewritten to a checked form that keeps today's behaviour for every valid input:
- indexing and slicing → `get`, `get(..)`, `split_at_checked`, `first`/`last`, iterators or pattern matching, returning the crate's existing error where a value can be missing;
- casts → `try_from`/`try_into` with the existing error, or a wider type where the value cannot overflow by construction;
- `let _ =` on a must-use value → handle or log the error with the crate's existing pattern;
- `unreachable!` → a type or match that makes the case impossible, or the crate's internal error.

R4: Shutdown (`server/src/main.rs`). If installing the Ctrl-C handler fails, log a warning with the error and wait for the other shutdown signal only (on non-Unix: never resolve from Ctrl-C); the server keeps running. A unit test covers the choice between "signal received" and "handler failed" through a small function that takes the handler's result.

## Edge cases
E1: `cargo clippy --workspace --all-targets -- -D warnings` passes with the new lints and no `#[allow]` attribute anywhere in `backend/`.
E2: The full test suite passes unchanged apart from R2's `unreachable!` replacements.

## Deviations
