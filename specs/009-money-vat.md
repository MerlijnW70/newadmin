# 009: Money, Quantities, VAT and Document Totals (EN 16931-Compatible), with Property Tests

## Overview
Phase 1 starts here. Every amount on a quote or invoice is computed by the backend (ARCHITECTURE D1). Clients only display results.

This job adds the pure calculation core to `kernel`:
- money in integer cents;
- exact decimal quantities and unit prices;
- VAT rates and categories;
- one well-defined rounding rule;
- line and document totals, including a document-level percentage discount.

It has no database, no HTTP and no I/O.

**Totals follow EN 16931**, the European e-invoicing standard behind UBL and Peppol. The Dutch B2B e-invoicing mandate (2030) is built on it, so a later UBL export (job 015) must not need different arithmetic. In practice that means:
- line net amounts are rounded to cents;
- VAT is computed **per VAT group** (category + rate) on that group's taxable amount, not per line, and then rounded (BR-CO-17);
- a document discount is an allowance split per VAT group.

All arithmetic is checked. Overflow is an error, never a panic and never a silent wrap.

Ground rules, as before:
- Add only what is listed.
- No Rust file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- No product name.

```lightjob-scope
backend/Cargo.toml
backend/Cargo.lock
backend/crates/kernel/Cargo.toml
backend/crates/kernel/src/lib.rs
backend/crates/kernel/src/money/mod.rs
backend/crates/kernel/src/money/amount.rs
backend/crates/kernel/src/money/decimal.rs
backend/crates/kernel/src/money/vat.rs
backend/crates/kernel/src/money/totals.rs
backend/crates/kernel/src/money/error.rs
backend/crates/kernel/tests/money_examples.rs
backend/crates/kernel/tests/money_properties.rs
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

R1: Dependencies.
- Add `rust_decimal` at its current major version as a workspace dependency. Use it in `kernel` with default features off, except `std`; no `serde` feature is needed yet.
- Add `proptest` at its current major version as a dev-dependency of `kernel`.
- Add no other new crates.

R2: Errors (`money/error.rs`).
- `MoneyError` derives `thiserror::Error` and has these variants:
  - `Overflow`
  - `CurrencyMismatch`
  - `InvalidQuantity`
  - `InvalidPrice`
  - `InvalidRate`
  - `InvalidDiscount`
- `impl From<MoneyError> for AppError`:
  - `Overflow` maps to `AppError::Internal` with a fixed message.
  - Every other variant maps to `AppError::BadRequest` with a snake_case code, for example `invalid_quantity`.

R3: Currency and money (`money/amount.rs`).
- **Currency.** `enum Currency { Eur }`, with `code()` returning `"EUR"` and `minor_units()` returning `2`. Matches are exhaustive, so adding a currency later forces every decision to be made explicitly.
- **Money.** `struct Money { cents: i64, currency: Currency }`, with `Copy`, `Eq` and `Ord` within one currency.
  - Constructors and accessors: `Money::from_cents(cents, currency)`, `cents()`, `currency()` and `zero(currency)`.
  - Checked arithmetic: `checked_add` and `checked_sub` return `Result<Money, MoneyError>`, with `CurrencyMismatch` when the currencies differ. `checked_neg` returns an error for `i64::MIN`.
  - `Money::sum(iter, currency)` is checked.
  - `to_plain_string()` gives a dot decimal with exactly two places, such as `"-1234.05"`, for UBL and exports. It does no locale formatting; that is the UI's job.

R4: Quantities and prices (`money/decimal.rs`).
- **Quantity.** `Quantity(Decimal)` has at most **4** decimal places and an absolute value of at most **1 000 000 000**. It may be negative, for credit notes.
- **Unit price.** `UnitPrice { amount: Decimal, currency }` has at most **4** decimal places, which matters for tier prices such as €0.0125, and an absolute value of at most **10 000 000 000**.
- **Parsing.** `Quantity::parse(&str)` and `UnitPrice::parse(&str, currency)` accept only an optional `-`, digits, and an optional `.` followed by digits. They reject commas, exponents, spaces, `+`, empty strings and `.5`-style input, so the API never guesses locale formats.
- **Out-of-range values.** A value outside the limits gives `InvalidQuantity` or `InvalidPrice`.
- **Constructors.** `from_decimal` constructors apply the same limits.

R5: Rounding.
- There is exactly one function, `round_to_cents(Decimal) -> Result<i64, MoneyError>`. It rounds to 2 decimals with **half away from zero** (commercial rounding) and converts with a checked conversion.
- It is used everywhere amounts are rounded, and nothing else rounds.

R6: VAT (`money/vat.rs`).
- **Categories.** `enum VatCategory`, using the EN 16931 / UNCL5305 codes:

  | Variant | Code | Meaning |
  |---|---|---|
  | `Standard` | `S` | standard rated |
  | `Zero` | `Z` | zero rated |
  | `Exempt` | `E` | exempt |
  | `ReverseCharge` | `AE` | reverse charge |
  | `IntraCommunity` | `K` | intra-community supply |
  | `Export` | `G` | export outside the EU |
  | `OutsideScope` | `O` | outside the scope of VAT |

  `code()` returns the code from the table.
- **Rates.** `VatRate { category, basis_points: u32 }` is constructed through `VatRate::new`.
  - `Standard` requires `1..=10000` basis points.
  - Every other category requires `0`.
  - Anything else gives `InvalidRate`.
- **Presets.**
  - `VatRate::nl_standard()` is S 2100.
  - `VatRate::nl_reduced()` is S 900.
  - `VatRate::zero()` is Z 0.
- **Equality.** `VatRate` derives `Eq`, `Hash` and `Ord`. Its order (category code ascending, then basis points descending) gives a deterministic breakdown order.

R7: Line net (`money/totals.rs`). `line_net(qty: Quantity, price: UnitPrice) -> Result<Money, MoneyError>` returns `round_to_cents(qty × price)`. The product is computed in `Decimal` without intermediate rounding.

R8: Document totals (`money/totals.rs`).
- **Inputs.**
  - `DocumentInput { currency, lines: Vec<LineAmount { net: Money, vat: VatRate }>, discount: Option<Discount> }`.
  - `Discount::Percent { basis_points: u32 }` must be in `0..=10000`, otherwise it gives `InvalidDiscount`.
- **Computation.** `compute_totals(&DocumentInput) -> Result<Totals, MoneyError>` works as follows:
  1. Every line's currency must equal the document currency, otherwise it gives `CurrencyMismatch`.
  2. Group the lines by `VatRate`. A group's `lines_net` is the sum of its lines' `net`.
  3. A group's `allowance` is `round_to_cents(lines_net × basis_points / 10000)`, or 0 when there is no discount.
  4. A group's `taxable` is `lines_net − allowance`.
  5. A group's `tax` is `round_to_cents(taxable × rate_basis_points / 10000)`.
  6. On the document level:
     - `lines_net` is the sum of all group `lines_net`;
     - `allowance_total` is the sum of all allowances;
     - `tax_exclusive` is `lines_net − allowance_total`;
     - `vat_total` is the sum of all group `tax`;
     - `payable` is `tax_exclusive + vat_total`.
- **Output.** `Totals { lines_net, allowance_total, tax_exclusive, vat_total, payable, breakdown: Vec<VatGroup { rate, lines_net, allowance, taxable, tax }> }`. The breakdown is ordered by the `VatRate` order.
- **Empty documents.** A document with no lines gives all-zero totals and an empty breakdown.

R9: Public surface. `kernel::money` re-exports all of the types and functions above. `kernel/src/lib.rs` adds `pub mod money;`.

R10: Tests.
- `money_examples.rs` covers E1 to E6 with exact values.
- `money_properties.rs` covers E7 with `proptest`, using at least 256 cases per property and bounded generators so that runs stay fast.

## Edge cases

E1: Rounding:
- `round_to_cents` of `0.005` is 1, of `-0.005` is -1, of `0.0049` is 0, and of `2.675` is 268.
- `line_net(3, 0.3333)` is 1.00.
- `line_net(2500000, 0.0125)` is 31250.00.
- `line_net(-2, 10.005)` is -20.01.

E2: Worked document example: lines €100.00 at S 21%, €50.00 at S 9% and €10.00 at Z 0%, with a 5% discount.

| Group | Allowance | Taxable | Tax |
|---|---|---|---|
| S 21% | 5.00 | 95.00 | 19.95 |
| S 9% | 2.50 | 47.50 | 4.28 (4.275 rounds up) |
| Z 0% | 0.50 | 9.50 | 0.00 |

The document totals are `lines_net` 160.00, `allowance_total` 8.00, `tax_exclusive` 152.00, `vat_total` 24.23 and `payable` 176.23. The breakdown order is S 21%, S 9%, Z.

E3: VAT is computed per group, not per line. Three lines of €0.10 at 21% give a group tax of 0.06 (0.30 × 0.21 = 0.063). Per-line rounding would have given 0.03 × 3 = 0.09, which is wrong.

E4: Validation:
- `VatRate::new(Standard, 0)`, `VatRate::new(Zero, 900)` and `VatRate::new(Standard, 10001)` all give `InvalidRate`.
- `Discount` with 10001 basis points gives `InvalidDiscount`.
- `Quantity::parse` gives `InvalidQuantity` for `"1,5"`, `"1e3"`, `" 1"`, `""`, `"1.23456"` and `"1000000001"`.
- `UnitPrice::parse("0.0125")` succeeds.

E5: Errors instead of panics:
- `Money::from_cents(i64::MAX, Eur).checked_add(1 cent)` gives `Overflow`.
- A document whose line sums overflow gives `Overflow`.
- `CurrencyMismatch` cannot be reached while `Currency` has a single variant. Do not add a fake currency to test it. The mismatch checks still exist, so adding a currency later is safe, and they get tested then.
- `AppError::from(MoneyError::InvalidQuantity)` is a `BadRequest` with code `invalid_quantity`.

E6: `to_plain_string()` of -1234.05 and of 0 gives `"-1234.05"` and `"0.00"`.

E7: Properties, over random lines (net within ±10^9 cents, rates drawn from the presets plus random S rates) and an optional discount:
- **P1:** `payable == tax_exclusive + vat_total` and `tax_exclusive == lines_net − allowance_total`.
- **P2:** the breakdown's sums equal the document's `lines_net`, `allowance_total` and `vat_total`.
- **P3:** shuffling the lines gives identical totals.
- **P4:** negating every line negates every total and group amount. This follows from half-away-from-zero rounding.
- **P5:** every group's `tax` is within 0.5 cent of the exact `taxable × rate`.
- **P6:** `line_net` is within 0.5 cent of the exact `qty × price`, and `round_to_cents` is idempotent on whole cents.
- **P7:** `compute_totals` never panics. It returns `Ok` or `Overflow` for extreme inputs.

## Deviations
None.
