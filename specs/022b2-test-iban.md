# 022b2: Allowed Test IBAN in the Idempotency Test

## Overview
`api/tests/idempotency_http.rs` uses a Dutch example IBAN. The project rule is that test data uses only the approved non-Dutch test IBANs. This job replaces it.

```lightjob-scope
backend/crates/api/tests/idempotency_http.rs
```

```lightjob-gate
docker compose -f infra/docker-compose.yml up -d --wait
cargo fmt --manifest-path backend/Cargo.toml --all -- --check
cargo clippy --manifest-path backend/Cargo.toml --workspace --all-targets --locked -- -D warnings
cargo test --manifest-path backend/Cargo.toml -p api --test idempotency_http --locked
node tools/check-file-size.mjs
```

## Requirements

R1: In `api/tests/idempotency_http.rs`, the organization profile IBAN becomes `BE68539007547034`. Nothing else changes. If the profile validation needs a matching BIC or country, use the values that pass for that IBAN, and touch nothing else.

R2: After the change, `git grep -nE "NL[0-9]{2}[A-Z]{4}[0-9]{10}"` finds nothing in the repository.

## Edge cases

E1: The test still issues F-2026-0001 and replays as before.

## Deviations
None.
