# 008f: i18n for Any Number of Languages (Locale Registry), Locale-Aware Formatting

## Overview
The owner wants NewAdmin to be multi-language. Today `@app/i18n` supports exactly `nl` and `en`, and that pair is spelled out by hand in several places:
- the `Locale` union;
- the `SUPPORTED` array;
- the `messages` object;
- the test's `LOCALES` list.

Adding a third language means editing all of them, and forgetting one compiles fine in places. This job fixes that at the root:
- One **locale registry** is the single source of truth.
- The `Locale` type, negotiation, the `messages` map and the tests are all **derived** from it.
- Adding a language means adding one messages file and one registry entry, and the compiler and tests enforce completeness.

The job also adds **locale-aware formatting** for numbers, money and dates on `Intl`. `1234.5` then shows as `1.234,50` in Dutch and `1,234.50` in English, and nothing hand-formats numbers.

**No new language is added in this job.** `nl` stays the default and `en` the reference set.

Ground rules, as before:
- Add only what is listed.
- No file over 500 lines.
- No comments.
- No product name.

```lightjob-scope
packages/i18n/src/index.ts
packages/i18n/src/locale.ts
packages/i18n/src/registry.ts
packages/i18n/src/format.ts
tsconfig.base.json
packages/i18n/tsconfig.json
packages/api-client/tsconfig.json
packages/design-web/tsconfig.json
packages/logic/tsconfig.json
packages/tokens/tsconfig.json
apps/web/tsconfig.json
packages/i18n/test/i18n.test.ts
packages/i18n/test/keys.test-d.ts
packages/i18n/test/format.test.ts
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

R1: Registry (`src/registry.ts`).
- Export `LOCALE_REGISTRY` as a `const` object keyed by language code. Each entry is `{ messages: Messages, name: string, intl: string }`:
  - `name` is the language's own name ("endonym"), for a future language picker.
  - `intl` is the BCP 47 tag used for `Intl` formatting.
- Current entries:
  - `nl`: `{ messages: nl, name: "Nederlands", intl: "nl-NL" }`
  - `en`: `{ messages: en, name: "English", intl: "en-GB" }`
- The registry is declared with `satisfies Record<string, LocaleEntry>`, so a new entry whose `messages` lacks a key, or has an extra key, fails to compile.

R2: Derived locale API (`src/locale.ts`).
- `type Locale = keyof typeof LOCALE_REGISTRY`.
- `LOCALES: readonly Locale[]` is derived from the registry's keys, in registry order.
- `DEFAULT_LOCALE` is `"nl"`.
- `negotiateLocale` keeps its exact current behaviour, but checks membership against `LOCALES` instead of a hand-written list. Remove `SUPPORTED`.

R3: Index.
- `messages` is derived from the registry: one entry per locale, mapping it to its `messages`. It keeps the type `Record<Locale, Messages>` and the same runtime shape as today, so `messages.nl` and `messages.en` keep working for existing callers.
- `t` and `errorMessage` are unchanged in behaviour.
- New exports:
  - `LOCALES`;
  - `localeName(locale)`, which returns the endonym;
  - the formatting functions from R4.

R4: Formatting (`src/format.ts`). All functions take a `Locale` and use the registry's `intl` tag.

| Function | Behaviour | Example (nl / en) |
|---|---|---|
| `formatNumber(locale, value: number, { minDecimals?, maxDecimals? })` | grouping on; decimals default to 0..2 | `1.234,5` / `1,234.5` |
| `formatMoney(locale, cents: bigint \| number, currency: string)` | currency style; exact cents to 2 decimals; negative values keep their sign | `€ 1.234,50` / `€1,234.50` |
| `formatDecimal(locale, value: string)` | takes the backend's plain dot-decimal string (for example a quantity `"2500000.0125"`); splits it into integer and fraction **as strings**, then groups the integer part with the locale's separators. The value is never parsed into a JS `number`, so large or precise values are never rounded | `2.500.000,0125` / `2,500,000.0125` |
| `formatDate(locale, isoDate: string)` | a calendar date (`YYYY-MM-DD`) in the locale's medium date style; the date is interpreted in UTC, so it never shifts by a day | `10 dec 2026` / `10 Dec 2026` |

- **Money conversion.** `formatMoney` turns integer cents into a decimal **without floating-point error**: integer division and remainder on `bigint`, and a value of type `number` is first checked with `Number.isSafeInteger`. It passes a string to `Intl.NumberFormat.format`, which ES2023 accepts as an exact decimal.
- **ES2023 baseline (v2).** The string overload of `Intl.NumberFormat.format` is typed only from ES2023, and the packages that consume the i18n sources compile them with their own `lib`. The language baseline therefore moves to ES2023 in one place for the whole workspace, never per package:
  - `tsconfig.base.json` sets `"target": "ES2023"`;
  - every package and app `tsconfig.json` replaces `ES2022` with `ES2023` in its `lib` and keeps its other entries (`DOM`, `DOM.Iterable`) unchanged.

  No type assertion may be used to get around the typing.
- **Invalid input** (a non-safe-integer number, or a malformed decimal or date string) throws a `RangeError` with a fixed message. A bad value coming from the backend is a programming error, not user input.
- **Expected outputs.** The exact outputs depend on the ICU data of the Node and browser version, for example the space after `€` in Dutch. The tests therefore build each expected value from `Intl.NumberFormat` and `Intl.DateTimeFormat` with the same tag, with one exception: the hand-checked decimal-separator and grouping characters listed in E3.

R5: Tests derived from the registry.
- **Iterate over the registry.** `i18n.test.ts` replaces its hard-coded `LOCALES` with the exported `LOCALES`. Every per-locale assertion then runs for every registered language:
  - non-empty texts;
  - key order equal to `en`;
  - shell keys;
  - error codes.
- **Translated, not copied.** Assertions that compare texts between two specific languages, such as "translated" (nl differs from en), stay as they are.
- **New locale-API test.** `LOCALES` equals `Object.keys(LOCALE_REGISTRY)`, contains `DEFAULT_LOCALE`, and has no duplicates. Every entry has a non-empty `name`, and an `intl` tag that `Intl.getCanonicalLocales` accepts unchanged.
- **Type tests.** `keys.test-d.ts` adds these checks:
  - `Locale` equals `keyof typeof LOCALE_REGISTRY`.
  - A registry-shaped object whose entry lacks a message key is a type error (`@ts-expect-error`).
  - `t` accepts every `Locale`.

## Edge cases

E1: `negotiateLocale` keeps its existing tests unchanged: region and case are ignored, the first supported language wins, and the default is the fallback.

E2: `formatMoney`:
- `"nl"`, 123450, `"EUR"` equals `Intl.NumberFormat("nl-NL", {style: "currency", currency: "EUR"}).format("1234.50")`;
- `-5` cents gives the negative of `0.05`;
- `0` formats as zero;
- the cents value `9007199254740993n`, as a bigint, keeps all of its digits in the integer part (`90071992547409`) and `.93` cents;
- a non-integer number such as `1.5` throws a `RangeError`.

E3: Separators in the output:
- `formatNumber("nl", 1234.5)` contains `","` as the decimal separator and `"."` for grouping;
- `formatNumber("en", 1234.5)` uses the opposite;
- `formatDecimal("nl", "2500000.0125")` is exactly `"2.500.000,0125"`;
- `formatDecimal("en", "-0.5")` is exactly `"-0.5"`;
- `formatDecimal` throws a `RangeError` for `"1,5"`, `"1e3"` and `""`.

E4: `formatDate("nl", "2026-12-10")` and `formatDate("en", …)` equal `Intl.DateTimeFormat(tag, {dateStyle: "medium", timeZone: "UTC"})` applied to that UTC date. A malformed date, such as `"2026-13-40"` or `"10-12-2026"`, throws a `RangeError`.

E5: `localeName("nl")` is `"Nederlands"` and `localeName("en")` is `"English"`.

## Deviations
None.
