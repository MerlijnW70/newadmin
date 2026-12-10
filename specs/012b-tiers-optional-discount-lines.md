# 012b: Document Lines: Tier Prices (Staffels), Optional Lines and Discount Lines

## Overview
This job extends the document lines from 012a with three features:

- **Tier prices (staffel).** A line may carry quantity tiers, such as "from 100 pieces €0.90, from 1000 pieces €0.75".
  - The line's **effective unit price** is the price of the highest tier whose `from_quantity` is at or below the line's quantity.
  - Below the first tier, the line's own `unit_price` applies.
  - This is volume pricing: all units get the tier price. It is not graduated pricing.
  - The view also shows the **next tier**, so the user (and later the AI) can say "order 100 and pay €0.90 each".
- **Optional lines** (quotes only). An optional line is shown to the client but is **excluded from the totals**. The view reports the optional lines' net sum separately.
- **Discount lines.** A line of kind `discount` is a negative amount with its own VAT rate. In EN 16931 terms it is a negative line, so it flows through 009's totals unchanged and needs no special case in UBL later.

Ground rules, as before:
- Add only what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name.

```lightjob-scope
backend/migrations/0009_line_extras.sql
backend/crates/documents/src/lib.rs
backend/crates/documents/src/model.rs
backend/crates/documents/src/validate.rs
backend/crates/documents/src/extras.rs
backend/crates/documents/src/tiers.rs
backend/crates/documents/src/view.rs
backend/crates/documents/src/lines.rs
backend/crates/documents/src/query.rs
backend/crates/documents/tests/extras.rs
backend/crates/documents/tests/lines.rs
backend/crates/documents/tests/documents.rs
backend/crates/api/tests/documents_http.rs
backend/crates/api/tests/contract.rs
contract/openapi.json
packages/api-client/src/generated/schema.d.ts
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

R1: Migration `0009_line_extras.sql`.

New columns on `document_lines`:

| Column | Definition |
|---|---|
| `kind` | `text NOT NULL DEFAULT 'item' CHECK (kind IN ('item','discount'))` |
| `optional` | `boolean NOT NULL DEFAULT false` |

Table-level check: `CHECK (NOT (kind = 'discount' AND optional))`.

New table `document_line_tiers`:

| Column | Definition |
|---|---|
| `line_id` | `uuid NOT NULL REFERENCES document_lines(id) ON DELETE CASCADE` |
| `organization_id` | `uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE` |
| `from_quantity` | `numeric(16,4) NOT NULL CHECK (from_quantity > 0)` |
| `unit_price` | `numeric(18,4) NOT NULL` |

- Primary key `(line_id, from_quantity)`.
- RLS is enabled and forced, with the standard fail-closed `FOR ALL` tenant policy.
- Grant SELECT, INSERT and DELETE to `app_tenant`. Tiers are replaced as a whole, never updated in place.

R2: Input (`model.rs`). `LineInput` gains three optional fields. When they are omitted, every existing 012a request behaves exactly as before.

| Field | Type | Default |
|---|---|---|
| `kind` | `Option<String>` | `"item"` |
| `optional` | `Option<bool>` | `false` |
| `tiers` | `Option<Vec<TierInput { from_quantity: String, unit_price: String }>>` | none |

R3: Validation (`extras.rs`, `tiers.rs`). These errors are collected together with the 012a line errors in the same single `AppError::Validation`.

| Field | Rule | Error code |
|---|---|---|
| `line.kind` | must be `item` or `discount` | `invalid_kind` |
| `line.unit_price` | when the kind is `discount`, the price must be **negative** | `discount_must_be_negative` |
| `line.optional` | `true` only on a **quote** | `optional_not_allowed` |
| `line.optional` | a discount line is never optional | `optional_not_allowed` |
| `line.tiers` | only on `item` lines | `tiers_not_allowed` |
| `line.tiers` | at most 20 tiers | `too_many_tiers` |
| `line.tiers[i].from_quantity` | must parse with `Quantity::parse` and be greater than 0 | `invalid_quantity` |
| `line.tiers[i].unit_price` | must parse with `UnitPrice::parse` | `invalid_price` |
| `line.tiers` | `from_quantity` strictly ascending in input order, so no duplicates | `tiers_not_ascending` |

- Field names use the index, for example `line.tiers[2].unit_price`.

R4: Effective price (`tiers.rs`). `effective_unit_price(quantity, unit_price, tiers) -> UnitPrice`:
- It compares against `|quantity|`, so a credit or negative quantity uses the same tier as its positive counterpart.
- It picks the tier with the largest `from_quantity` that is at most `|quantity|`. With no such tier, it returns `unit_price`.
- `next_tier(quantity, tiers)` returns the first tier with `from_quantity > |quantity|`, or `None`.
- Line `net` is `line_net(quantity, effective_unit_price)`.
- This is a pure function. Unit tests cover:
  - the exact boundary, where `quantity == from_quantity` takes that tier;
  - a quantity between tiers;
  - a quantity below the first tier;
  - a quantity above the last tier;
  - a negative quantity;
  - an empty tier list.

R5: Totals and view (`view.rs`).
- Optional lines are **left out** of the `DocumentInput` passed to `compute_totals`.
- The view adds `optional_lines_net`: the sum of the optional lines' `net`, as a plain string, `"0.00"` when there are none.
- Each line view gains:
  - `kind`;
  - `optional`;
  - `tiers`, ascending, with quantity and price as canonical strings like the 012a fields;
  - `effective_unit_price`;
  - `next_tier`, either `{ from_quantity, unit_price }` or `null`.
- In `list_documents`, `payable` excludes optional lines, the same as the full view.

R6: Commands (`lines.rs`).
- `add_line` and `update_line` store `kind` and `optional`, and **replace** the line's tiers as a whole: they delete the old tiers and insert the new ones, in the same transaction.
- `update_header` that changes `kind` does not exist; the kind of a document is fixed at creation. So the "quote only" rule for optional lines is checked against the stored document kind.
- Everything else from 012a is unchanged: the version claim, positions, the line limit and the audit.

R7: Contract. `contract/openapi.json` and `schema.d.ts` are regenerated. `contract.rs` stays at 33 operations and asserts that the `LineInput` schema has the properties `kind`, `optional` and `tiers`.

R8: Tests.
- `documents/tests/extras.rs` covers E1 to E6.
- The existing 012a tests keep passing unchanged, which proves the defaults.
- `api/tests/documents_http.rs` gains E7.

## Edge cases

E1: Tiers. A line has quantity `"250"`, unit price `"1.00"`, and tiers `[{100, "0.90"}, {1000, "0.75"}]`.
- The view gives `effective_unit_price` `"0.9"`, `net` `"225.00"` and `next_tier` `{ "1000", "0.75" }`.
- Changing the quantity to `"1000"` gives `"0.75"`, net `"750.00"` and `next_tier` `null`.
- With quantity `"99"`, the base price `"1"` applies, giving net `"99.00"`, and `next_tier` is `{ "100", "0.9" }`.

E2: Tier validation. Tiers `[{100,"0.90"},{100,"0.80"},{0,"1"},{"x","y"}]` give, in one 422:
- `tiers_not_ascending`;
- `invalid_quantity` for `from_quantity` 0 and for `"x"`;
- `invalid_price` for `"y"`.

21 tiers give `too_many_tiers`. Tiers on a discount line give `tiers_not_allowed`.

E3: Optional lines. A quote has a line of 100.00 at 21% and an optional line of 50.00 at 21%.
- `payable` is `"121.00"` and `optional_lines_net` is `"50.00"`.
- Making the line non-optional through `update_line` gives `payable` `"181.50"`.
- On an **invoice**, `optional: true` gives `optional_not_allowed`.

E4: Discount line. Lines of 200.00 at 21% plus a discount line `"-50.00"` at 21% give `lines_net` `"150.00"`, `vat_total` `"31.50"` and `payable` `"181.50"`.
- A discount line with a price of `"50.00"` gives `discount_must_be_negative`.
- A discount line that is also optional gives `optional_not_allowed`.

E5: Replace semantics. An `update_line` that sends no `tiers` removes the existing tiers. After that, `effective_unit_price` equals the base price.

E6: Isolation. Tiers of tenant A's lines are never visible to tenant B. Deleting a line deletes its tiers through the cascade.

E7: Over HTTP:
- adding a tiered line returns 201 with `effective_unit_price` and `next_tier`;
- an invalid tier list returns 422 with the indexed field names.

## Deviations
None.
