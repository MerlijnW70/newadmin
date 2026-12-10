# 008a: Design Tokens: One Source, Themes, Generated CSS Variables and a TS Object

## Overview
Job 007b is merged, so the pnpm workspace exists with `packages/api-client`.

ARCHITECTURE §7 separates design from logic. Every colour, spacing step, radius and font is a **semantic token**, such as `surface`, `text-muted`, `accent` or `danger`, and no component ever contains a raw colour. On the web, tokens become CSS variables, so switching theme means swapping variable values. React Native has no CSS variables, so it gets the same tokens as a typed TS object.

This job creates `packages/tokens`:
- a single JSON source with a light and a dark theme;
- a generator that writes `tokens.css` and `tokens.ts`;
- a drift test, like the one in 007b;
- an **accessibility test** that checks WCAG contrast for the colour pairs the design will use.

Ground rules, as before:
- Add only what is listed.
- No source file over 500 lines.
- No code comments, except the generated-file header.
- No product name outside `app.toml`.
- Pin every version exactly.

```lightjob-scope
pnpm-lock.yaml
packages/tokens/package.json
packages/tokens/tsconfig.json
packages/tokens/tokens.json
packages/tokens/scripts/generate.ts
packages/tokens/src/generated/tokens.css
packages/tokens/src/generated/tokens.ts
packages/tokens/src/index.ts
packages/tokens/src/contrast.ts
packages/tokens/test/generated.test.ts
packages/tokens/test/tokens.test.ts
packages/tokens/test/contrast.test.ts
```

```lightjob-gate
docker compose -f infra/docker-compose.yml up -d --wait
cargo fmt --manifest-path backend/Cargo.toml --all -- --check
cargo clippy --manifest-path backend/Cargo.toml --workspace --all-targets --locked -- -D warnings
cargo test --manifest-path backend/Cargo.toml --workspace --locked
pnpm install --frozen-lockfile
pnpm -r run typecheck
pnpm -r run test
node tools/check-file-size.mjs
```

## Requirements

R1: Package `@app/tokens`.
- **Manifest.** `type: module` and `private: true`. The `exports` map has `"."` pointing to `src/index.ts` and `"./tokens.css"` pointing to `src/generated/tokens.css`.
- **Dependencies.** None at runtime. As dev dependencies, use the same exact versions of `typescript`, `vitest` and `@types/node` that `@app/api-client` uses.
- **Scripts.**
  - `generate`: `node scripts/generate.ts`. Node 24 runs TypeScript natively through type stripping, so the generator is plain TypeScript and is fully type-checked by `tsc` with strict settings. No JSDoc, and `checkJs` is not turned off. Use only erasable TypeScript syntax: no enums and no namespaces.
  - `typecheck`: `tsc --noEmit -p .`
  - `test`: `vitest run --typecheck`
- **`tsconfig.json`** extends `../../tsconfig.base.json` and includes `src`, `test` and `scripts`. Tests import the generator without a file extension, which Bundler resolution supports.

R2: Source (`tokens.json`). This is the only place where design values live.
- **`color`.** Two themes, `light` and `dark`. Each theme defines exactly these semantic keys:
  - `surface`, `surface-raised`, `surface-sunken`
  - `text`, `text-muted`, `text-inverse`
  - `border`, `border-strong`
  - `accent`, `accent-hover`, `accent-contrast`
  - `danger`, `danger-contrast`
  - `success`, `success-contrast`
  - `warning`, `warning-contrast`
  - `focus`

  Values are 6-digit hex strings (`#rrggbb`). The worker picks a calm, neutral business palette with one accent colour.
- **`space`.** Keys `0`, `1`, `2`, `3`, `4`, `5`, `6`, `8`, `10`, `12`, `16`, mapped to rem strings on a 0.25rem step. For example, `4` maps to `"1rem"`.
- **`radius`.** `none`, `sm`, `md`, `lg` and `full`.
- **`font`.**
  - `family`: `sans` and `mono`, as system font stacks with no web-font download.
  - `size`: `xs`, `sm`, `md`, `lg`, `xl` and `2xl`, in rem.
  - `weight`: `regular` (400), `medium` (500) and `bold` (650).
  - `leading`: `tight`, `normal` and `relaxed`.
- **`shadow`.** `sm` and `md`.

  The `space`, `radius`, `font` and `shadow` groups are shared by both themes.

R3: Generator (`scripts/generate.ts`).
- **`render()`.** It exports `async function render(): Promise<{ css: string; ts: string }>`. It writes the files only when run directly. The output is LF-only and ends with a newline.
- **Header.** Each generated file starts with one header line naming the source and the script. This is the only comment allowed.
- **`tokens.css`.**
  - `:root` holds the light colours and all the shared tokens.
  - `:root[data-theme="dark"]` holds only the dark colours.
  - `@media (prefers-color-scheme: dark) { :root:not([data-theme="light"]) { …dark colours… } }` applies the dark colours when the system asks for them, unless light is forced.
  - Variable names are `--<group>-<key>`. For example `--color-text-muted`, `--space-4`, `--radius-md`, `--font-size-sm` and `--font-family-sans`.
  - Keys appear in the order of `tokens.json`.
- **`tokens.ts`.** It exports `const tokens = { … } as const`, which has the same structure as `tokens.json`. It also exports the type `ThemeName = "light" | "dark"` and the type `ColorToken`, the union of the colour keys.
- **Determinism.** Running the generator twice gives byte-identical output.

R4: Public surface (`src/index.ts`).
- It re-exports `tokens`, `ThemeName` and `ColorToken`.
- It exports `cssVar(group, key)`, which returns `var(--group-key)`. The function is typed so that only existing groups and keys compile.

R5: Contrast (`src/contrast.ts`). It provides `relativeLuminance(hex)` and `contrastRatio(a, b)`, following the WCAG 2.x definitions. Both are pure functions.

R6: Tests.
- `generated.test.ts`: E1.
- `tokens.test.ts`: E2 to E4.
- `contrast.test.ts`: E5 and E6.

## Edge cases

E1: `render()` equals the checked-in `tokens.css` and `tokens.ts` byte for byte. Otherwise the test fails with the hint `run pnpm --filter @app/tokens generate`.
E2: Both themes have exactly the same set of colour keys as the R2 list, with no extras and none missing. Every value matches `^#[0-9a-f]{6}$`, in lowercase.
E3: The CSS contains a `--color-<key>` declaration for every colour key under `:root`, under `[data-theme="dark"]` and under the media query. It also contains every `space`, `radius`, `font` and `shadow` variable.
E4: `cssVar("color", "text-muted")` returns `"var(--color-text-muted)"`. `cssVar("color", "nope")` is a type error, which a `.test-d`-style `expectTypeOf` or `@ts-expect-error` assertion shows. The assertion is placed in `tokens.test.ts` because vitest runs with `--typecheck`.
E5: `contrastRatio` gives these known values within a tolerance of 0.01:
- `#000000` against `#ffffff`: 21
- `#ffffff` against `#ffffff`: 1
- `#777777` against `#ffffff`: about 4.48

E6: In **both** themes, every pair below reaches WCAG AA, which is 4.5:1:
- `text` on `surface`, `surface-raised` and `surface-sunken`;
- `text-muted` on `surface` and on `surface-raised`;
- `accent-contrast` on `accent` and on `accent-hover`;
- `danger-contrast` on `danger`;
- `success-contrast` on `success`;
- `warning-contrast` on `warning`;
- `text-inverse` on `text`.

`focus` against `surface` must reach at least 3:1, which is WCAG 1.4.11 for non-text contrast. If the chosen palette fails, change the palette, never the threshold.

## Deviations
None.
