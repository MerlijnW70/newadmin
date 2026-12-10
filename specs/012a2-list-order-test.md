# 012a2: Document List Test Derives Its Expected Order from the Documented Sort Key

## Overview
The merge gate of job 65 failed on `documents/tests/documents.rs::e8_list_pages_newest_first_and_filters`. That test has nothing to do with the job's change.

The list is ordered by `created_at DESC, id DESC` (`documents/src/query.rs`), with `id` as the documented tie-break. The test assumes that seven documents created in quick succession all get distinct `created_at` values. So it expects exactly the reversed creation order.

When two documents share a timestamp, their relative order is decided by their random UUIDs. The list is correct; the test's expectation is wrong. That makes the test fail intermittently.

**Fix:** the test derives its expected order from the documented sort key instead of from creation order. The production ordering is unchanged.

Ground rules, as before:
- Add only what is listed.
- No file over 500 lines.
- No comments.

```lightjob-scope
backend/crates/documents/tests/documents.rs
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

R1: The expected order in `e8_list_pages_newest_first_and_filters` is computed by:
1. reading each created document's `created_at` and `id`;
2. sorting by `created_at` descending, then `id` descending, exactly as `query.rs` orders the list.

The paging assertions, page sizes `[3, 3, 1]` and the filter assertions stay as they are.

R2: No sleeps, clock manipulation or retries are added. The test must be deterministic whether timestamps tie or not.

R3: Any other test in `documents/tests/documents.rs` that assumes creation order equals list order is fixed the same way.

## Edge cases

E1: Forced tie. Seven documents whose `created_at` values are set equal by a direct `UPDATE` in the test (the test database user may do that) still pass. The expected order is then pure `id DESC`.

E2: Distinct timestamps. The test passes when every timestamp is distinct.

E3: Repetition. `cargo test -p documents --test documents` passes 20 times in a row locally. The delivery notes record this.

## Deviations
None.
