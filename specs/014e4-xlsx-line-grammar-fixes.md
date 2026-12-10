# 014e4: XLSX Line Grammar: Leading-Minus Amounts and Derived Quantities

## Overview
A local dry run of a real Rompslomp invoice export through the merged 014e3 endpoint showed two line forms that the 014e3 grammar (R3) does not cover. The dry run used the owner's own file, kept outside the repo, and wrote nothing.

The two cases below are fictional, but their shape is taken from that export:

1. **The minus sign comes before the euro sign.** For example:
   ```
   1.0x | Return | -€ 166,00 p.st. | -€ 166,00 excl. btw | Btw: hoog (21%) | -€ 200,86 incl. btw
   ```
   014e3 only accepts `€ -166,00`, so this line fails with `invalid_line`.
2. **A line has no quantity segment, and its unit price and line net have opposite signs.** For example:
   ```
   Repair surcharge | -€ 50,00 p.st. | € 50,00 excl. btw | Btw: hoog (21%) | € 60,50 incl. btw
   ```
   The document's `Bedrag excl. BTW` confirms that the line counts as **+50.00**, so the hidden quantity is −1. 014e3 assumes a quantity of 1 when the segment is missing. That reads the line as −50.00, a 100.00 error on a historic invoice.

**The fix:**
- Both amount notations are accepted.
- The quantity is never invented. When the quantity segment is absent, it is **derived exactly** from line net ÷ unit price.
- Every line is checked: quantity × unit price must equal the line net that the source printed. A line that does not reconcile is an error, never a silent guess.

Ground rules, as before:
- Add only what is listed.
- No file over 500 lines.
- No `unwrap`, `expect` or `panic` outside tests.
- No comments.
- Fictional test data only.

```lightjob-scope
backend/crates/rompslomp/src/xlsx_lines.rs
backend/crates/rompslomp/tests/xlsx.rs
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

R1: Amount notation. `dutch_amount` accepts a sign either directly before the number (`€ -166,00`) or before the euro sign (`-€ 166,00`), with optional spaces between the sign, the `€` and the number. Both forms give `-166.00`. Every other 014e3 amount rule stays the same.

R2: Derived quantity. When the first segment is not a quantity (014e3 R3), the quantity is `line net ÷ unit price`.
- The result must be **exact**, using decimal arithmetic with no float, and have at most 4 decimals.
- If the unit price is 0, or the division is not exact, the line gets the error `lines[i].quantity` / `underivable_quantity`.
- A unit price of 0 with a net of 0 is the one exception: it gives quantity `1`.

R3: Reconciliation. For every line, whether its quantity is explicit or derived, `quantity × unit price`, rounded half away from zero to 2 decimals, must equal the source line net. Otherwise the line gets the error `lines[i]` / `line_mismatch`.

R4: Tests. Unit tests cover:
- both minus notations;
- a derived quantity of −1 and one of 2.5;
- an underivable quantity, such as net 10.00 at price 3.00;
- a price of 0 with a net of 0;
- a `line_mismatch` on an explicit quantity;
- the two fictional lines from the overview, as integration cases in `tests/xlsx.rs`.

## Edge cases

E1: `1.0x | Return | -€ 166,00 p.st. | -€ 166,00 excl. btw | Btw: hoog (21%) | -€ 200,86 incl. btw` gives quantity `1.0` and unit price `-166.00`, and it reconciles.

E2: `Repair surcharge | -€ 50,00 p.st. | € 50,00 excl. btw | Btw: hoog (21%) | € 60,50 incl. btw` gives description `Repair surcharge`, quantity `-1`, unit price `-50.00`, and a line net in NewAdmin of `+50.00`.

E3: `Hours | € 3,00 p.st. | € 10,00 excl. btw | …` gives the error `lines[0].quantity` / `underivable_quantity`.

E4: `2.0x | Item | € 3,00 p.st. | € 7,00 excl. btw | …` gives the error `lines[0]` / `line_mismatch`.

E5: The 014e3 E1 cases still parse exactly as before.

## Deviations
None.
