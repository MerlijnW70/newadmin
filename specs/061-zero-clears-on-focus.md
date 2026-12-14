# 061: A zero in a number field clears when the user starts entering a value

## Overview
The owner's request (2026-12-14): when a number field holds 0 and the user wants to enter a value, the 0 must disappear.

Today a new line starts with price `0`. Clicking into the field leaves the cursor next to the 0, so typing 95 gives `095` or `950`, and the user has to delete the 0 first. The same happens in the quantity field and in the tier fields when they hold a zero.

Structural fix: one shared decimal input in `design-web` that every decimal field of the line editor uses. When it gets focus and its value is a zero, it shows an empty field. Leaving it empty puts the zero back. The rule lives in one place, so a future number field gets it by using the component.

Not in this job: fields that are not decimal amounts or quantities (text, dates, selects, the MFA code), the HTML design mocks, and any backend change.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No comments.
- No product name in code, tests, commits or notes.
- Fictional test data only.
- No raw colour, size or spacing values outside the tokens (the existing no-raw-values test).

```lightjob-scope
packages/logic/src/line_preview.ts
packages/logic/src/index.ts
packages/logic/test/line_preview.test.ts
packages/design-web/src/primitives/DecimalInput.tsx
packages/design-web/src/index.ts
packages/design-web/src/document/LineWrite.tsx
packages/design-web/src/document/TiersPanel.tsx
packages/design-web/test/decimal-input.test.tsx
packages/design-web/test/lines-write.test.tsx
apps/web/test/app.test.tsx
```

```lightjob-gate
pnpm install --frozen-lockfile
pnpm -r run typecheck
pnpm --filter @app/web run build
pnpm -r run test
node tools/check-file-size.mjs
```

## Requirements

R1: Zero test (`logic/src/line_preview.ts`). `isZeroText(text)` is true when the text parses as a decimal equal to zero in the editor's notation ("0", "0.00", "0,00", "-0", with surrounding spaces), using the existing `parseScaled`; false for an empty text and for anything that does not parse. Exported from `@app/logic`.

R2: `DecimalInput` (`design-web/src/primitives/DecimalInput.tsx`).
- It renders the same `<input type="text" inputMode="decimal">` as today, takes `value`, `onChange(text)`, `id`, `className`, `aria-label` and the invalid props, and passes any other input attribute through.
- **Focus:** when its `value` is a zero (R1), the field shows empty while it has focus. The draft value is not changed by focusing.
- **Typing:** from then on the field shows exactly what the user types and reports it through `onChange`.
- **Blur:** if the field is empty when it loses focus, `onChange` gets the zero text the field held at focus, so the draft is the same as before. If the user typed a value, that value stays.
- A non-zero value behaves exactly as a plain input: nothing is cleared or selected.
- Keyboard and screen reader behaviour is unchanged: same label, same id, same `aria-invalid` and `aria-describedby`.

R3: Users. The quantity and unit-price inputs in `LineWrite.tsx` and the from-quantity and price inputs in `TiersPanel.tsx` use `DecimalInput`. No other change to these components.

R4: Tests.
- `logic/test/line_preview.test.ts`: `isZeroText` for each case in R1.
- `design-web/test/decimal-input.test.tsx`: E1 to E4.
- `design-web/test/lines-write.test.tsx`: E5.

R5 (v2): `apps/web/test/app.test.tsx`, test "app sources have no CSS files and no inline styles", walks the whole package folder including `node_modules` and `dist` and only then filters them out. Under load it passes its 5-second limit (it failed the gate of delivery 1). It lists the top level of the package, skips `node_modules` and `dist` there, and walks only the remaining entries; what it asserts is unchanged. No timeout is raised.

## Edge cases
E1: Value "0": focus shows an empty field; typing "95" shows "95" and reports "95"; blur keeps "95".
E2: Value "0.00": focus shows empty; blur without typing reports "0.00" (or reports nothing and the shown value returns to "0.00"); the draft ends as "0.00" either way.
E3: Value "12.50": focus shows "12.50"; typing appends as in a plain input.
E4: Value "0": focus, type "7", delete it again, blur: the field shows the zero again and the draft is "0".
E5: In the lines editor, a new line's price field (value "0"): click, type "95", the line total shows 95.00 for quantity 1, not 950.00 or 095.

## Deviations
