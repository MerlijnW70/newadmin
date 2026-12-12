# 031e: Split the test files that sit at the 500-line limit

## Overview
16 test files are at 495–500 lines. Any later change to them breaks the 500-line rule. Squeezing them is not allowed, so each such change turns into a scope question and an off-topic split inside a feature job; this happened in jobs 107 and 108.

This job splits them **by topic** now, so each file keeps room to grow. It is tests only: no production code changes, and no test is added, removed or weakened.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Never squeeze code to fit a size limit.

```lightjob-scope
backend/crates/api/tests/**
backend/crates/oauth/tests/**
backend/crates/proposals/tests/**
backend/crates/invoicing/tests/**
backend/crates/pdf/tests/**
backend/crates/einvoice/tests/**
backend/crates/inbox/tests/**
backend/crates/commands/tests/**
backend/crates/org/tests/**
backend/crates/payments/tests/**
backend/crates/ai/tests/**
backend/crates/numbering/tests/**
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

R1: Split these files so that each resulting file is **at most 400 lines**:

| Crate | Files |
|---|---|
| api | `idempotency_http.rs`, `mcp_http.rs`, `oauth_http.rs` |
| oauth | `authorize.rs` |
| proposals | `proposals.rs`, `apply.rs` |
| invoicing | `credit.rs`, `issue.rs` |
| pdf | `layout.rs` |
| einvoice | `ubl.rs` |
| inbox | `ubl_read.rs` |
| commands | `commands.rs` |
| org | `profile.rs` |
| payments | `payments.rs` |
| ai | `agent.rs` |
| numbering | `numbering.rs` |

Split by topic, using the spec R ids the tests already carry where that helps. Name new files after their topic, for example `oauth_consent_http.rs` and `oauth_tokens_http.rs`.

R2: Shared helpers.
- Helpers used by more than one resulting file go into that crate's existing `tests/support/` module, or a new `tests/support/<topic>.rs`, following the crate's existing pattern (`mod support;` or `#[path]`).
- No helper may be copied into two files.
- Helpers used by one file only stay in it.

R3: No change in coverage.
- Every test keeps its name and body; only its file and imports change.
- Report the result of `cargo test --workspace -- --list` before and after: the per-crate test counts and the sorted test-name lists must be identical, apart from the file prefixes.
- E1 of 031d stays as delivered unless the split makes room. If it does, the oauth consent tool list may go back to a set comparison; report which you did.

R4: Nothing outside those test directories changes.

## Edge cases

E1: Tests that share a `TestDb` or global state through a file-level `static` keep that sharing within one file, or move it into support unchanged.

## Deviations
None.
