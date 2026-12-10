# 008e: Base Document Styles and a Native `color-scheme` per Theme

## Overview
Job 008d is merged. The app runs, and the full browser flow works: register, sign in, reload, sign out, a wrong password, then signing in again. Opening it in the browser showed two visual defects. Both have the same root cause: **the document itself is never styled**.

1. **The page background stops below the content.** `AuthLayout` and `SignedIn` paint `var(--color-surface)` with `min-height: 100%`, but `html`, `body` and `#root` have no height and no background. The body also keeps the browser's default margin. In the dark theme, everything below the card is white.
2. **Native form controls ignore the theme.** No `color-scheme` is declared, so the browser draws native parts in the light scheme even in the dark theme. Inputs that Chrome autofills, or marks for its password manager, turn light grey. The same goes for scrollbars and other native widgets.

The fix belongs in the layers that own these concerns:
- The **tokens** declare the native `color-scheme` that belongs to each theme.
- **design-web** ships one base stylesheet for the document. It is token-only, like all other design CSS.

The app shell then imports that stylesheet once. Patching individual components, for example with an inset `box-shadow` over autofill, is explicitly not the fix.

Ground rules, as before:
- Add only what is listed.
- No file over 500 lines.
- No comments, except the generated header and the allowed `@ts-expect-error` lines.
- No product name.
- Pin every version exactly.

```lightjob-scope
packages/tokens/scripts/generate.ts
packages/tokens/src/generated/tokens.css
packages/tokens/test/tokens.test.ts
packages/design-web/package.json
packages/design-web/src/base.css
packages/design-web/src/auth/AuthLayout.module.css
packages/design-web/src/shell/SignedIn.module.css
packages/design-web/src/shell/Splash.module.css
packages/design-web/test/no-raw-values.test.ts
packages/design-web/test/base.test.ts
apps/web/src/main.tsx
apps/web/test/app.test.tsx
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

R1: `color-scheme` per theme (tokens generator).
- The generated `tokens.css` declares `color-scheme: light;` in the `:root` block.
- It declares `color-scheme: dark;` in both the `:root[data-theme="dark"]` block and the `prefers-color-scheme: dark` block.
- The value comes from the theme name, so a theme named `dark` gets `dark` and every other theme gets `light`. No list of themes is hard-coded twice.
- Apart from these declarations, the regenerated `tokens.css` is byte-identical. `tokens.ts` does not change.

R2: Base stylesheet (`design-web/src/base.css`).
- It is exported from the package as `@app/design-web/base.css`, with a matching `exports` entry in `package.json`.
- It contains only element and ID selectors for `html`, `body` and `#root`:
  - `html` and `body` have `margin: 0` and `height: 100%`.
  - `body` has `background: var(--color-surface)`, `color: var(--color-text)`, the sans font family and the normal leading tokens, and `-webkit-font-smoothing: antialiased` is optional.
  - `#root` has `min-height: 100%` and `display: flex` with `flex-direction: column`, so screens can fill the height.
- The stylesheet is token-only and passes the no-raw-values scanner. The scanner's file set includes `src/base.css`, and `100%` and `0` are already allowed. No other scanner rule changes.

R3: Screens fill the height.
- `AuthLayout`'s page, `Splash` and `SignedIn`'s root use `flex: 1` inside `#root`, in place of the `min-height: 100%` that relied on a parent with a height. The rest of their styling stays the same.
- Nothing is sized in viewport units, so no `vh` and no `dvh`.

R4: App shell. `apps/web/src/main.tsx` imports `@app/design-web/base.css` once, after `@app/tokens/tokens.css`. The app still has no CSS files of its own.

R5: Tests.
- `tokens.test.ts` covers E1.
- `design-web/test/base.test.ts` covers E2 by parsing `base.css` as text.
- The `app.test.tsx` import-order check covers E3.

## Edge cases

E1: The generated CSS has exactly one `color-scheme: light` (in `:root`) and exactly two `color-scheme: dark` (in the dark selector and inside the media query). Removing one of them from the checked-in file makes the existing drift test fail.
E2: `base.css` sets `margin: 0` and `height: 100%` on `html` and on `body`, sets the body background to `var(--color-surface)` and the colour to `var(--color-text)`, and contains no class selectors. The no-raw-values scanner reports no findings for it.
E3: `main.tsx` imports `tokens.css` first and then `base.css`, exactly once each. The test reads the source and checks the order.

## Deviations
None.
