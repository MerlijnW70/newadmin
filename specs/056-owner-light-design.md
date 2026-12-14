# 056: The owner's light design only; fit fixes in the lines editor

## Overview
The owner supplied one design, `design/body.html`. It is light: white cards on a slate-50 page, slate text, indigo for the active and selected state, rose for discounts, emerald for savings. The app however has a second, dark theme, which nobody designed. It switches on whenever the operating system is set to dark. On the owner's machine the app therefore shows a design they never made.

This job makes the app follow the owner's design only:

1. **One theme.** The dark theme is removed. One light colour set remains, with the colours of the owner's design.
2. **Design palette.** The light colours are taken from the design's palette.
3. **Fit fixes.** Three defects seen in the running app are fixed:
   - The package-quantity select cuts off its value: "1.000" shows as "1.00".
   - The client view's option cards are narrow and their text ("Standaard") overflows the card. In the design they fill the description column in equal columns.
   - The signed-in page is narrower than the design's page width (`max-w-7xl`, 80rem).

The owner will design a dark theme later, if they want one. Until then nothing in the app may offer or follow one.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No comments.
- No product name in code, tests, commits or notes.
- No raw colours, lengths or inline styles in design-web; tokens only.
- Contrast is checked by the existing contrast test.

```lightjob-scope
packages/tokens/tokens.json
packages/tokens/scripts/generate.ts
packages/tokens/src/index.ts
packages/tokens/src/generated/tokens.css
packages/tokens/src/generated/tokens.ts
packages/tokens/test/tokens.test.ts
packages/tokens/test/contrast.test.ts
packages/tokens/test/generated.test.ts
packages/design-web/src/shell/SignedIn.module.css
packages/design-web/src/document/LineWrite.tsx
packages/design-web/src/document/LineWrite.module.css
packages/design-web/src/document/LineClient.tsx
packages/design-web/src/document/LineClient.module.css
packages/design-web/src/document/LineScan.module.css
packages/design-web/src/document/TiersPanel.module.css
packages/design-web/src/document/Panels.module.css
packages/design-web/src/document/TotalsCard.module.css
packages/design-web/src/document/LinesEditor.module.css
packages/design-web/test/lines-write.test.tsx
packages/design-web/test/lines-scan-client.test.tsx
packages/design-web/test/no-raw-values.test.ts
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

R1: One theme.
- `tokens.json` has one colour set: `color` holds the colour tokens directly, with no theme level.
- The generator writes them under `:root` with `color-scheme: light`. It writes no `data-theme` selector and no `prefers-color-scheme` block.
- `ThemeName` and every theme concept are removed from the generator, `src/index.ts` and the generated files; nothing forwards or aliases them.
- The token tests assert:
  - the generated CSS contains no `dark`, no `data-theme` and no `prefers-color-scheme`;
  - every colour token is declared exactly once.
- The contrast test checks the same pairs as now, on the one set.

R2: Design palette. Each colour token takes the value of the Tailwind shade the design uses for that role:

| Role | Tokens | Design shade |
|---|---|---|
| Page background | surface | slate-50 |
| Cards | surface-raised | white |
| Sunken areas | surface-sunken | slate-100 |
| Text | text | slate-900 |
| Muted text | text-muted | slate-500 or the darker slate shade that passes contrast |
| Borders | border | slate-200 |
| Strong borders | border-strong | slate-300 or the darker shade that passes the non-text contrast |
| Active and accent | accent, accent-hover | indigo-600, indigo-700 |
| Focus | focus | indigo-500 |
| Selected | selected, selected-surface | indigo-600 on indigo-50 |
| Discount | discount, discount-surface | rose-600 on rose-50 |

- New tokens `saving` and `saving-surface` (emerald-700 on emerald-50) are used for the saving badges ("−21%"), as in the design. The contrast test gets the pair.
- The `danger`, `success` and `warning` roles keep their values unless the design shows them.
- Where a design shade fails its contrast pair, the next darker shade of the same hue is used. The delivery notes list each such case.

R3: Fit.
- **Quantity select.** The package-quantity select is wide enough for the longest package quantity it lists, formatted in the locale. Its value is never clipped. The unit select stays beside it as in the design.
- **Option cards.** The client view's option cards sit in a grid of equal columns that fills the description column: as in the design: package cards in two columns (`grid-cols-1 sm:grid-cols-2`) and unit-tier options in three (`grid-cols-1 sm:grid-cols-3`) from the narrow breakpoint up, one column below it. A card's text wraps inside the card and never overflows it.
- **Page width.** The signed-in page's main area uses a new size token `content-wide` (80rem, the design's `max-w-7xl`). `content` stays for the other users of that token.

R4: Tests.
- The token tests and contrast test as in R1 and R2.
- `lines-write.test.tsx`: the package-quantity select lists every package quantity in full, formatted (for example "1.000" and "2.500" in nl).
- `lines-scan-client.test.tsx`: the option cards render inside one grid container, with the saving badge using the saving role class.
- The existing `no-raw-values` test covers every changed CSS module; its assertion on the signed-in `.main` width expects `var(--size-content-wide)` and the token `size-content-wide` exists.

## Edge cases

E1: System set to dark. Rendering with a dark colour-scheme preference gives the same colours as light. The generated CSS has no rule that depends on the preference.

E2: Long package quantity. A package line with packages 500, 1000 and 25000 shows "25.000" in full in the select in nl.

E3: Narrow width. Below the narrow breakpoint the option cards stack in one column and the "Standaard" card's text stays inside the card.

## Deviations
None.
