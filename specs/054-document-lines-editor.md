# 054: Document lines editor (owner's design)

## Overview
The owner supplied the design for the body of the invoice and quote screen: `design/body.html`. It is a line editor with three views and a totals card:

- **Write view** ("Schrijf-stand"): one active line is edited in a five-column grid (quantity and unit, description, price, VAT, net) with a row menu (⋮). Under the active line: the date strip, the optional-line notice, the details panel, the tiers panel (per unit or per package, with a "default choice on the quote" radio), and an action bar (+ Line, Details, Tiers chip).
- **Scan view** ("Scan-stand"): every line compact and read-only, for checking a document quickly.
- **Client view** ("Klantweergave"): how the client sees the quote: optional lines with a checkbox to include them, package lines as option cards with the saving per unit, details and dates in reading form.
- **Totals card** ("Overzicht"): discount, subtotal excl. VAT, VAT per rate, total, and the optional lines left out; sticky next to the lines on wide screens, below them on narrow ones.

The design is a static mock: Tailwind from a CDN, its own JavaScript state, its own number formatting. This job builds it on the app's own layers: tokens for every value, design-web components that only render, logic hooks that talk to the API, and i18n for every text. It edits lines through the existing line endpoints, with the line model of 053.

Amounts: saved values always come from the server. While the user types, the row and the totals card show a **preview** computed by one pure function in logic. To keep that preview equal to the server, both sides are tested against one shared file of examples.

Not in this job: the document header, the client picker, the document list, sending, the app route and screen that host the editor (next job), and a public quote page. The editor takes a loaded document and reports edits; the host decides where it lives.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No comments.
- No product name in code, tests, commits or notes.
- Fictional test data only.
- No raw colours, lengths or inline styles in design-web (the existing `no-raw-values` test); every value is a token.
- Every user-facing text is an i18n key in en and nl; no text in components.
- Accessible as in 048: labels for every control, focus visible and kept on edits, the row menu and the view switch operable by keyboard, live region for save errors, nothing conveyed by colour alone.
- Nothing is loaded from another host: no CDN, no web fonts from elsewhere.

```lightjob-scope
packages/tokens/tokens.json
packages/tokens/src/generated/tokens.css
packages/tokens/src/generated/tokens.ts
packages/tokens/test/tokens.test.ts
packages/tokens/test/contrast.test.ts
packages/logic/src/line_preview.ts
packages/logic/src/document_lines.ts
packages/logic/src/index.ts
packages/logic/test/line_preview.test.ts
packages/logic/test/document_lines.test.tsx
packages/design-web/src/document/LinesEditor.tsx
packages/design-web/src/document/LinesEditor.module.css
packages/design-web/src/document/ViewSwitch.tsx
packages/design-web/src/document/LineWrite.tsx
packages/design-web/src/document/LineWrite.module.css
packages/design-web/src/document/LineScan.tsx
packages/design-web/src/document/LineScan.module.css
packages/design-web/src/document/LineClient.tsx
packages/design-web/src/document/LineClient.module.css
packages/design-web/src/document/LineMenu.tsx
packages/design-web/src/document/LineMenu.module.css
packages/design-web/src/document/TiersPanel.tsx
packages/design-web/src/document/TiersPanel.module.css
packages/design-web/src/document/DetailsPanel.tsx
packages/design-web/src/document/DateStrip.tsx
packages/design-web/src/document/Panels.module.css
packages/design-web/src/document/TotalsCard.tsx
packages/design-web/src/document/TotalsCard.module.css
packages/design-web/src/index.ts
packages/design-web/test/lines-write.test.tsx
packages/design-web/test/lines-scan-client.test.tsx
packages/design-web/test/totals-card.test.tsx
packages/i18n/src/messages/en.ts
packages/i18n/src/messages/nl.ts
contract/examples/line-amounts.json
backend/crates/documents/tests/line_amount_examples.rs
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

R1: Tokens.
- Add what the design needs as tokens, in both themes where they are colours: a radius `xl`, the line grid column widths (`size-line-qty`, `size-line-price`, `size-line-vat`, `size-line-net`, `size-line-action`, `size-line-description-min`), the totals card width (`size-totals`), the wide-layout breakpoint, and colour roles for the discount accent, the optional notice and the selected option (each with a contrast pair checked by the existing contrast test).
- The sans font family lists `Inter` first, then the existing system stack. No font file is added in this job.
- Regenerate the generated token files.

R2: Preview (`logic/src/line_preview.ts`, pure, no React).
- `previewLine(input)` gives net, effective unit price, applied tier and next tier for a line input as the editor holds it (strings), with the server's rules of 053: unit tiers, package mode, discount lines, rounding. It uses exact decimal arithmetic, never floating point.
- `previewTotals(lines, { docKind, documentDiscount, included })` gives discount, subtotal, VAT per rate, total, and the count and sum of optional lines left out. On a quote, optional lines count only when `included` contains them (the client view); in the write and scan views they are left out, as on the server.
- Invalid input gives `undefined` for the affected amounts, never `NaN` or a thrown error.

R3: Shared examples.
- `contract/examples/line-amounts.json`: at least 20 cases (unit lines, unit tiers at and between boundaries, package lines, discount lines, mixed VAT rates, optional lines, a document discount, rounding at half cents), each with input and the expected line and document amounts.
- `backend/crates/documents/tests/line_amount_examples.rs` checks every case against the server's calculation; `logic/test/line_preview.test.ts` checks every case against the preview. A change to either side that breaks agreement fails a test.

R4: Data (`logic/src/document_lines.ts`).
- `useDocumentLines(document)`: the editor's state for one document: lines from the server, the active line, the open panel, and the unsaved edits of the active line.
- Edits save through the existing endpoints: add (with position), update, delete, move, each with the document `version`. Duplicate is an add of a copy right after the line. A save replaces the line with the server's answer; field errors map onto the line's fields; a version conflict reloads the document and keeps the user's unsaved text so nothing typed is lost.
- Saving happens when focus leaves the active line or the user picks another line, adds a line or switches view, not on every key press.
- An issued document opens read-only: write view is not offered.

R5: Components (`design-web/src/document/`), render only.
- `LinesEditor` lays out the view switch, the lines and the `TotalsCard` as in the design: side by side from the wide breakpoint, stacked below it. The document kind (quote or invoice) comes from the document; there is no kind switch.
- `LineWrite`: the five-column row and the row menu with, in this order: Tiers, Date, Optional line (quotes only), Discount line; then Move up, Move down, Duplicate, Delete. Items that do not apply are absent or disabled as in the design. Under the row: date strip, optional notice, details panel, tiers panel, action bar.
- `TiersPanel`: switch between per unit and per package, rows of from-quantity and price, add and remove rows, the default-choice radio (sets the line quantity in package mode), the live saving per tier, and the tier errors from the server or the preview.
- `LineScan`: compact read-only rows with description, details, date, quantity and unit, price, VAT and net; selecting a row opens it in the write view.
- `LineClient`: the client's reading view, as in the design; optional lines have an include checkbox; a line with tiers on a quote shows option cards: for a package line each package with its price and saving per unit; for a unit-tier line the line's own quantity as "Standaard" when it is below the first tier, then each tier with its price per unit and saving percentage. Choices in this view are local preview state for the totals card; they are not saved in this job.
- Where this spec and `design/body.html` differ in look or interaction, the design wins.
- `TotalsCard`: as in the design, values from the server for the saved state and from the preview while editing; amounts are never truncated and wrap on narrow widths.
- Numbers and money are formatted with the existing locale formatting of logic (048), in the document's currency.

R6: Texts (en / nl). One key per visible text and label of the design, under a `lines.` family (for example `lines.view.write` "Write view" / "Schrijf-stand", `lines.menu.tiers` "Tiers" / "Staffels", `lines.optional.notice` "Optional line — the client can tick it on the quote" / "Optionele regel — klant kan deze zelf aanvinken op de offerte", `lines.totals.title` "Overview" / "Overzicht"). Unit labels come from the `unit.` family; error texts from the existing `error.` family.

R7: Tests.
- `logic/test/line_preview.test.ts`: R3 examples, plus invalid input.
- `logic/test/document_lines.test.tsx`: E1 to E4.
- `design-web/test/lines-write.test.tsx`: E5 to E7.
- `design-web/test/lines-scan-client.test.tsx`: E8, E9.
- `design-web/test/totals-card.test.tsx`: E10.
- The existing `no-raw-values` test covers every new CSS module.

## Edge cases

E1: Save on leave. Typing a new price in the active line and moving focus to another line sends one update with the document version and shows the server's net.

E2: Field error. In package mode the quantity is a select of the package quantities, as in the design. When the server refuses an update with a field error (for example `package_quantity_not_a_tier` after another user changed the packages, or `invalid_quantity` on a unit line), the field shows the translated error and keeps the user's value; focus moves to it.

E3: Version conflict. An update answered with a stale-version error reloads the document; the active line shows the reloaded values with the user's unsaved description kept in the field, and a notice says the document changed.

E4: Issued document. An issued invoice opens in the scan view; the write view is not offered; the menu is absent.

E5: Preview while editing. In the write view, choosing 2500 in the quantity select of a package line with packages 500, 1000 and 2500 shows net 195.00 before saving and marks the 2500 package as the default choice; typing quantity 30 on a unit line with tiers 10 and 25 shows the 25 tier's price before saving.

E6: Row menu by keyboard. The menu opens with Enter on ⋮, moves with the arrow keys, closes with Escape and returns focus to ⋮; Move up is disabled on the first line.

E7: Discount line. Choosing Discount line turns the row into a discount (accent of the discount role, no tiers item, no optional item) and a positive price shows `discount_must_be_negative` from the server.

E8: Scan view. Every line shows on one compact row with its details and date; selecting a line on a draft opens it in the write view.

E9: Client view. On a quote with one optional line of 150.00 and a package line, ticking the optional line adds 150.00 and its VAT to the totals card; choosing the larger package updates the line and the totals; on a unit-tier line, choosing a tier option updates the line and the totals the same way; nothing is sent to the server.

E10: Totals card. A quote with lines at 21% and 9%, a discount line and an optional line left out shows discount, subtotal, VAT 21%, VAT 9%, total and "1 optional line left out", with amounts equal to the server's totals; an amount of 9,999,999,999.99 is shown in full.

## Deviations
None.
