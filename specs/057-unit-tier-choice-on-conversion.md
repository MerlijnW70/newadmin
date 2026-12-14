# 057: The client's tier choice carries over when a quote becomes an invoice

## Overview
On a quote, the client can choose a quantity for a line with tiers (the line editor's client view, 054):
- for a **package** line, one of the package quantities;
- for a **unit-tier** line (staffel per unit), the quote's own quantity ("Standard") or the start quantity of one of its tiers.

Converting a quote (`documents.convert_quote`) carries over the package choice through `packages` (053), but it has no way to carry over a unit-tier choice. The invoice then keeps the quote's quantity, and the client gets a different price than the one they chose.

Structural fix: conversion takes **one list of chosen quantities** for any line of the quote that has tiers, whatever its tier mode. The `packages` field is replaced by it, so there is one way to express a client's choice, not one per mode.

Not in this job: any UI, a public quote page for the client, and storing the client's choice on the quote itself.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines. Move inline tests to a sibling `*_tests.rs` file where a file would otherwise pass the limit.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name in code, tests, commits or notes.
- Fictional test data only.
- Every new user-facing code is a `kernel::Code`, declared once, with `error.<code>` texts in both en and nl.
- Issued documents stay immutable.

```lightjob-scope
backend/crates/invoicing/src/convert.rs
backend/crates/invoicing/src/convert_tests.rs
backend/crates/invoicing/src/choice.rs
backend/crates/invoicing/src/copy.rs
backend/crates/invoicing/src/codes.rs
backend/crates/invoicing/src/lib.rs
backend/crates/invoicing/tests/convert.rs
backend/crates/invoicing/tests/convert_choices.rs
backend/crates/invoicing/tests/events.rs
backend/crates/api/src/routes/issuing.rs
backend/crates/api/src/openapi.rs
backend/crates/api/tests/contract.rs
backend/crates/tools/src/registry.rs
contract/openapi.json
packages/api-client/src/generated/schema.d.ts
packages/i18n/src/messages/en.ts
packages/i18n/src/messages/nl.ts
packages/api-client/src/generated/error-codes.ts
tools/rust-codes.ts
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

R1: The command (`invoicing::ConvertQuote`).
- `packages: Option<Vec<PackageChoice>>` is replaced by `quantities: Option<Vec<QuantityChoice>>`, with `QuantityChoice { line_id: Uuid, quantity: String }`. `PackageChoice` is removed everywhere.
- A listed line must be a line of the quote **that has tiers** (package or unit mode). Any other id is refused with a field error on `quantities`, code `unknown_line`.
- **Package line:** the quantity must equal one of its tier quantities, as today; otherwise `quantities` / `package_quantity_not_a_tier`. The invoice line takes that quantity and that package's price.
- **Unit-tier line:** the quantity must equal the quote line's own quantity or the start quantity of one of its tiers; otherwise `quantities` / `quantity_not_offered` (new code). The invoice line takes that quantity and keeps the quote line's unit price and tiers, so its net follows the tier table exactly as for any unit-tier line.
- Quantities are compared as `kernel::money::Quantity` values, so "1000" and "1000.00" are the same choice.
- A line listed twice: the last choice wins (as today).
- A line not listed keeps the quote's quantity (as today). The optional-lines choice (`include_optional`) is unchanged and independent.
- All checks run before anything is written; a refused conversion writes nothing.

R2: One choice path.
- The choice logic (loading the tiered lines of the quote, matching each choice, producing the per-line quantity and optional price) lives in one module, `invoicing/src/choice.rs`, used by `convert.rs`.
- `copy.rs` takes the chosen per-line quantity and an **optional** price: a package choice sets the price, a unit-tier choice leaves the stored unit price. The credit-note copy (`Lines::Negated`) is unchanged.
- The tier rows are read with the document's currency through the same path the documents crate uses for stored prices; no second parsing path.

R3: API and contract.
- `POST /api/v1/documents/{id}/convert` body: `packages` is replaced by `quantities` with the shape above.
- Regenerate `contract/openapi.json` and the TypeScript `api-client` types; the contract test stays green.
- The AI tool description of `documents.convert_quote` in the tool registry says that it can include chosen optional lines and the client's chosen quantity for lines with tiers.

R4: Texts. `error.quantity_not_offered` in en ("Choose one of the offered quantities") and nl ("Kies een van de aangeboden aantallen"). The Rust code list and the internal/user code lists are updated through the existing tooling so the code-parity checks pass.

R5: Tests.
- Unit tests for `choice.rs`: package and unit-tier matching, unknown line, a line without tiers, equal quantities in different notation, last choice wins, each refusal's field and code.
- `invoicing/tests/convert_choices.rs` (database): E1 to E5 below. The existing package test in `tests/convert.rs` moves there and uses `quantities`.
- Every existing test that builds `ConvertQuote` uses `quantities: None`.

## Edge cases
E1: A quote with a unit-tier line "Flyers", quantity 250, unit price 1.00, tiers 500 → 0.80 and 1000 → 0.60. Convert with `quantities: [{ line, "1000" }]`: the invoice line has quantity 1000, unit price 1.00, the same tiers, and a net of 600.00. The invoice totals match.
E2: Same quote, choice "250": the invoice line has quantity 250 and net 250.00. Choice "750": refused, `quantities` / `quantity_not_offered`, and no invoice exists.
E3: A package line with tiers 500 → 95.00 and 1000 → 135.00: choice "1000" gives quantity 1000 and net 135.00 (as today); choice "750" is refused with `package_quantity_not_a_tier`.
E4: A choice for a line without tiers, or for a line of another document: refused, `quantities` / `unknown_line`.
E5: One conversion with a package choice, a unit-tier choice and an included optional line: all three are applied together; the not-chosen optional line is dropped.

## Deviations
