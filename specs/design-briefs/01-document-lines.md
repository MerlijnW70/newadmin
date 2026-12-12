# Design brief 01: Document lines (quote and invoice editor)

You can paste this into another session ("design this in an artifact"). It describes **what** a line can do, from the real backend contract. It says nothing about the look; the owner decides that.

## Context
- App: NewAdmin, an AI-first invoicing and quoting app for Dutch freelancers and small businesses, in NL and EN.
- Screen: the editor for a **quote** or an **invoice**. A document has a header (client, dates, notes, document discount) and an ordered list of **lines**, with the totals below.
- Every change goes to the API immediately, line by line. There is no local "save the whole document".
- The AI can propose the same changes. A ProposalCard then shows the difference per line, and the line component has to be able to show that too (see "Variants").

## Fields of a line (contract)

| Field | Type / rules | Notes |
|---|---|---|
| `description` | text, 1–2000 characters, multiline | required on invoices; may be empty in some cases (heading-like lines) |
| `quantity` | decimal, at most 4 decimals, \|q\| ≤ 1,000,000,000 | locale input: `1,5` (nl) and `1.5` (en) |
| `unit` | one of `piece, hour, day, week, month, year, kilometre, metre, square_metre, cubic_metre, kilogram, litre, lump_sum` | label per language (NL: stuk, uur, dag, week, maand, jaar, km, m, m², m³, kg, liter, post) |
| `unit_price` | decimal in euros, at most 4 decimals, \|p\| ≤ 10,000,000,000 | negative only on a discount line |
| `vat` | category plus rate in basis points | `S` standard: 2100 = 21%, 900 = 9% (any 1–10000 allowed); `Z` 0%; `E` exempt; `AE` reverse charge; `K` intra-EU; `G` export; `O` outside the VAT scope. Every category except `S` has rate 0 |
| `kind` | `item` (default) or `discount` | a discount line needs a negative price |
| `optional` | boolean | **only on quotes, and only on item lines**: the client may choose it; it does not count in the total |
| `tiers` | 0–20 tiers `{from_quantity, unit_price}`, strictly ascending | only on item lines; the price depends on the quantity |

## Calculated per line (from the server, read-only)
- `effective_unit_price`: the price after the tier for the current quantity.
- `next_tier`: the next tier, or none. Useful as a hint: "from 50 hours: €85.00".
- `net`: quantity × effective price, excluding VAT.

## Document totals (from the server)
- `lines_net`, `allowance_total` (the document discount, in basis points, 0–100%), `tax_exclusive`, `vat_total` and `payable`.
- `breakdown[]`: one row per VAT category and rate, with `lines_net`, `allowance`, `taxable` and `tax`.

## Actions on a line
- Add (at the end, or after a given line).
- Edit any field. Each change is saved per line, and the totals refresh.
- Delete.
- **Move** (drag, and with the keyboard: move up and down).
- Toggle optional (quotes only).
- Open the tier editor (add, edit and delete tiers, at most 20, ascending).
- Convert to a discount line, or the other way round.

## States and errors
- **Saving / saved / failed** per line, with retry; a retry sends the same idempotency key.
- **Field errors** (422) per field. Codes: `invalid_quantity`, `invalid_price`, `invalid_rate`, `invalid_unit`, `invalid_kind`, `discount_must_be_negative`, `optional_not_allowed`, `tiers_not_allowed`, `too_many_tiers`, `tiers_not_ascending`, `invalid_length`. The texts come from i18n (`error.<code>`).
- **Read-only:** an issued invoice cannot be edited. The lines are visible but locked.
- **Conflict (409):** someone else changed the document. Offer to reload.

## Variants the design must cover
1. Normal item line (a service per hour).
2. Item line with tiers, plus a hint for the next tier.
3. Discount line (negative).
4. Optional line on a quote (clearly not counted in the total).
5. Line with a VAT category other than 21% (for example reverse charge `AE`, with no VAT amount).
6. Line with a long, multiline description.
7. **Large numbers:** quantity 1,000,000 × price €9,999,999.9999 must be fully readable without overlap or truncation.
8. Read-only (issued invoice).
9. Line with field errors.
10. **Proposal diff:** the line as the AI proposes it, with a before and after per changed field.
11. Mobile width (≤ 390 px): the line folds; description first, then quantity, unit, price and VAT, with the net amount always visible.

## Example data (fictional)
- "Website design and development", 32.5 hours × €95.00, 21%. Tiers: from 40 hours €90.00, from 80 hours €85.00.
- "Hosting, annual subscription", 1 year × €240.00, 21%.
- "Discount for returning client", 1 lump sum × −€150.00, 21%.
- "Optional: SEO audit", 1 lump sum × €650.00, 21%, optional (quote).
- "Consultancy for a client in Belgium", 8 hours × €110.00, reverse charge (AE).

## Accessibility
- Fully keyboard-operable, including moving lines and the tier editor.
- Focus is visible.
- Errors are linked to their field (`aria-describedby`).
- Amounts are right-aligned, with tabular figures.

## Out of scope for this brief
- The document header, the client picker, sending, and the PDF. Those get their own briefs.
