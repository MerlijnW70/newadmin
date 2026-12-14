# 062: A discount line reads as a benefit, not as an error

## Overview
The owner's feedback (2026-12-14): a discount line is shown as a red bar, which feels like an error message.

The cause: the design uses rose for errors, overdue amounts and delete actions, and also for discount lines (a rose-tinted row background with rose text). So a discount looks like something went wrong.

The owner's design (`design/body.html`) is updated in the same change as this spec. A discount is a benefit for the client, so it uses the design's green "saving" colour family. A discount line has **no tinted background**: it looks like any other line, its title stays in the normal text colour, and only its amounts (and in write mode the left marker and the currency symbol) are green. The totals card's discount row is green.

Structural fix: the `discount` colour token becomes the green of the design (emerald-700, `#047857`, the same value as `saving`), the `discount-surface` token is removed, and the line components stop tinting discount rows and titles. Everything follows from the token, so no component hard-codes the colour.

Not in this job: any other colour, the errors and overdue states (they stay rose), behaviour, texts, and the HTML design mocks (already updated).

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No comments.
- No product name in code, tests, commits or notes.
- No raw colour, size or spacing values outside the tokens (the existing no-raw-values test).

```lightjob-scope
packages/tokens/tokens.json
packages/tokens/src/generated/tokens.css
packages/tokens/src/generated/tokens.ts
packages/tokens/test/tokens.test.ts
packages/tokens/test/contrast.test.ts
packages/design-web/src/document/LineClient.module.css
packages/design-web/src/document/LineScan.module.css
packages/design-web/src/document/LineWrite.module.css
packages/design-web/src/document/TotalsCard.module.css
packages/design-web/test/lines-scan-client.test.tsx
packages/design-web/test/lines-write.test.tsx
packages/design-web/test/totals-card.test.tsx
packages/design-web/test/no-raw-values.test.ts
```

```lightjob-gate
pnpm install --frozen-lockfile
pnpm --filter @app/tokens run generate
git diff --exit-code packages/tokens/src/generated
pnpm -r run typecheck
pnpm --filter @app/web run build
pnpm -r run test
node tools/check-file-size.mjs
```

## Requirements

R1: Tokens (`packages/tokens/tokens.json`, then regenerate with the existing script).
- `discount` is `#047857`.
- `discount-surface` is removed. No other token changes.
- `tokens.test.ts` expects the new palette. Its assertion that the old rose shade fails contrast on `discount-surface` is removed with the token.
- `contrast.test.ts`: the pair `discount` on `discount-surface` is removed; `discount` on `surface-raised` stays (and passes 4.5:1), and `discount` on `surface` is added for the scan and client views.

R2: Line components (CSS only).
- `LineClient.module.css` and `LineScan.module.css`: `.discount` no longer sets a background; the discount row has the same background as a normal line. The title of a discount line uses the normal text colour; its net and end amounts use `--color-discount`.
- `LineWrite.module.css`: the left marker of a discount line stays `--color-discount` (now green). The title input uses the normal text colour; the number, net and currency symbol use `--color-discount`.
- `TotalsCard.module.css`: the discount row keeps using `--color-discount` (now green); no other change.

R3: Tests.
- Existing tests that assert a discount colour or token are updated to R1 and R2.
- `design-web/test/no-raw-values.test.ts` gets one more rule: every `var(--…)` in a `design-web` stylesheet names a custom property that the generated `tokens.css` defines. A reference to an unknown or removed token (such as `--color-discount-surface`) is reported with file and line, like the existing raw-value findings, with a unit test for the rule. This keeps E3 true for every future token removal.

## Edge cases
E1: A quote with a line of 100.00 and a discount line of -10.00: in every view the discount line has no tinted background; its amount is green; its description is in the normal text colour; the totals card shows "Discount" / "Korting" in green.
E2: A field error on any line still shows in rose, as before.
E3: `grep -r "discount-surface" packages` finds nothing after the change.

## Deviations
