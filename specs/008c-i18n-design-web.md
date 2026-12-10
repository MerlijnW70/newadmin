# 008c: `i18n` (nl/en) and `design-web`: Accessible Login and Register Screens That Use Tokens Only

## Overview
Jobs 008a and 008b are merged:
- `@app/tokens` provides the CSS variables (`--color-*`, `--space-*`, `--radius-*`, `--font-*`, `--shadow-*`).
- `@app/logic` provides headless view contracts. `LoginFormView` and `RegisterFormView` report errors as **codes**, never as text.

This job adds the two layers that turn those contracts into a visible design (ARCHITECTURE §7):
- `@app/i18n` holds the translations (nl, en). It covers the UI labels and a message for every error code. Both the web and the mobile app use it.
- `@app/design-web` holds React components that render the view contracts. They are styled **only** through token CSS variables. A test enforces this, so the design can be swapped or re-themed without touching logic.

Styling uses **CSS Modules over the token variables**, instead of the Tailwind mentioned in ARCHITECTURE §7. This adds no build plugin and no runtime, the token variables are used directly, and the "no raw values" rule is easy to enforce. ARCHITECTURE §7 is updated to match.

The application shell (Vite, routing and the session gate) is the next job, 008d.

Ground rules, as before:
- Add only what is listed.
- No file over 500 lines.
- No comments, except allowed `@ts-expect-error` assertions in tests.
- No product name in code. The app name is a prop, which the shell reads from `/api/v1/meta`.
- Pin every version exactly.

```lightjob-scope
pnpm-lock.yaml
docs/ARCHITECTURE.md
packages/i18n/package.json
packages/i18n/tsconfig.json
packages/i18n/src/index.ts
packages/i18n/src/locale.ts
packages/i18n/src/messages/en.ts
packages/i18n/src/messages/nl.ts
packages/i18n/test/i18n.test.ts
packages/i18n/test/keys.test-d.ts
packages/design-web/package.json
packages/design-web/tsconfig.json
packages/design-web/vitest.config.ts
packages/design-web/src/index.ts
packages/design-web/src/css.d.ts
packages/design-web/src/primitives/TextField.tsx
packages/design-web/src/primitives/TextField.module.css
packages/design-web/src/primitives/Button.tsx
packages/design-web/src/primitives/Button.module.css
packages/design-web/src/primitives/FormError.tsx
packages/design-web/src/primitives/FormError.module.css
packages/design-web/src/auth/AuthLayout.tsx
packages/design-web/src/auth/AuthLayout.module.css
packages/design-web/src/auth/LoginForm.tsx
packages/design-web/src/auth/RegisterForm.tsx
packages/design-web/src/auth/Form.module.css
packages/design-web/test/helpers.tsx
packages/design-web/test/login.test.tsx
packages/design-web/test/register.test.tsx
packages/design-web/test/primitives.test.tsx
packages/design-web/test/no-raw-values.test.ts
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

R1: Package `@app/i18n`. It is plain TypeScript with no runtime dependencies and no React.
- **Locales.** `type Locale = "nl" | "en"` and `DEFAULT_LOCALE = "nl"`.
- **`negotiateLocale(preferred: readonly string[]): Locale`.**
  - It picks the first supported language from a list such as `navigator.languages`. Matching ignores region and case, so `nl-BE` gives `nl` and `EN-us` gives `en`.
  - It falls back to `DEFAULT_LOCALE`.
- **Messages.** `messages.en` is the reference object. `messages.nl` is typed to have **exactly** the same keys, so a missing or extra key is a compile error.
- **Label keys:**
  - `auth.login.title`, `auth.login.submit`, `auth.login.switch_to_register`
  - `auth.register.title`, `auth.register.submit`, `auth.register.switch_to_login`
  - `field.email`, `field.password`, `field.display_name`, `field.organization_name`
  - `field.password.hint`, which mentions 12 to 128 characters
- **Error keys.** `error.<code>` for every code that `@app/logic` can produce or that the server returns to these forms:
  - `required`
  - `invalid_email`
  - `password_length`
  - `invalid_length`
  - `invalid_credentials`
  - `rate_limited`
  - `signup_disabled`
  - `email_taken`
  - `unavailable`
  - `unknown_error`
- **`t(locale, key)`.** `key` is typed as the union of keys.
- **`errorMessage(locale, code: string)`.** It returns `error.<code>` when that key exists, and otherwise the `error.unknown_error` text. It never returns an empty string or the raw code.

R2: Package `@app/design-web`.
- **Manifest.** React components with `react` as a peer dependency.
- **Dependencies.** `@app/logic`, `@app/i18n` and `@app/tokens`, through `workspace:*`.
- **Dev dependencies.** The same pinned test stack as `@app/logic`: react, react-dom, their types, `@testing-library/react`, `@testing-library/dom`, jsdom, typescript, vitest and `@types/node`. Add `@testing-library/user-event`, pinned, for realistic typing.
- **Configuration.**
  - `css.d.ts` declares `*.module.css` as a readonly record of class names.
  - `vitest.config.ts` enables CSS Modules in tests, so class names resolve.

R3: Primitives (`src/primitives`).
- **`TextField`** takes `{ id, label, type, value, onChange(value), autoComplete, errors?: string[], hint?, required? }` and renders:
  - a `<label for>`;
  - an `<input>` with `aria-invalid` set when there are errors, and `aria-describedby` pointing to the hint and the error elements;
  - the hint;
  - each error as text.
- **`Button`** takes `{ type, disabled, busy, children }`. It sets `aria-busy` when busy and is disabled while busy.
- **`FormError`** takes `{ message?: string }`. With a message it renders `role="alert"`; with none it renders nothing.

R4: Screens (`src/auth`).
- **`AuthLayout`** takes `{ appName, title, children, footer? }`. It renders a centred card with the app name as a heading. It uses tokens for surface, raised surface, border, radius, shadow and spacing.
- **`LoginForm`** takes `{ view: LoginFormView, locale, appName, onSwitchToRegister }` and renders `view` exactly. It has:
  - email and password fields with `autoComplete` set to `email` and `current-password`;
  - field errors mapped through `errorMessage`;
  - the form error;
  - a submit button that is disabled when `!view.canSubmit` and busy when `view.submitting`;
  - a link-style button to switch to register.

  Submitting the `<form>` calls `preventDefault` and then `view.submit()`.
- **`RegisterForm`** works the same way for the four fields. It uses `autoComplete` `email`, `new-password`, `name` and `organization`, and shows the password hint.
- **No state.** The components hold no state of their own beyond the form element, and they never call the API. Everything comes from `view`.

R5: Token-only styling.
- **What the CSS may use.** All CSS uses `var(--color-*)`, `var(--space-*)`, `var(--radius-*)`, `var(--font-*)` and `var(--shadow-*)` for colours, spacing, radii, fonts and shadows.
- **What is allowed without a token.** Layout keywords (`flex`, `grid`, `auto`, `100%`), `0`, `1px` border widths, and the `outline-offset` of the focus ring.
- **Focus.** Focus is visible on every interactive element. It uses `:focus-visible` with `var(--color-focus)`.

R6: Public surface.
- `@app/i18n` exports `Locale`, `DEFAULT_LOCALE`, `negotiateLocale`, `t`, `errorMessage`, `messages` and the type `MessageKey`.
- `@app/design-web` exports `AuthLayout`, `LoginForm`, `RegisterForm`, `TextField`, `Button` and `FormError`.

R7: Architecture document. In `docs/ARCHITECTURE.md` §7, replace the Tailwind wording with "CSS Modules over the token CSS variables". Add one sentence giving the reason: no build plugin, the variables are used directly, and the token-only rule is enforced by a test.

R8: Tests.
- i18n: E1 and E2.
- design-web: E3 to E7. These use stub `view` objects built in `helpers.tsx` with `vi.fn()` callbacks, and use no network and no `@app/logic` hooks.

## Edge cases

E1: `negotiateLocale(["fr-FR", "nl-BE"])` returns `"nl"`. `negotiateLocale(["EN-us"])` returns `"en"`. `negotiateLocale([])` returns `"nl"`. `errorMessage("en", "nope")` equals the `error.unknown_error` English text. For every error code listed in R1, both locales give a non-empty message that differs from the code itself.
E2: Type-level checks:
- `messages.nl` has exactly the keys of `messages.en`.
- `t("en", "does.not.exist")` is a type error, asserted with `@ts-expect-error`.

E3: `LoginForm` with `fieldErrors.email = ["invalid_email"]` renders the email input with `aria-invalid="true"`. Its `aria-describedby` points to an element whose text is the localized `invalid_email` message. The password input has no `aria-invalid`.
E4: Typing in the email field with user-event calls `view.setEmail` with the typed value. Pressing Enter in the password field submits the form and calls `view.submit` once, with no page navigation.
E5: With `submitting: true`, the submit button is disabled and has `aria-busy="true"`. With `formError: "rate_limited"`, an element with `role="alert"` shows the localized text in both `nl` and `en`.
E6: `RegisterForm` renders four labelled inputs with the specified `autoComplete` values and the password hint. With `fieldErrors.password = ["password_length"]`, the password input is invalid and described by the localized message.
E7: `no-raw-values.test.ts` scans every `src/**/*.module.css` and `src/**/*.tsx` file. The test fails, naming the file and line, if it finds:
- a colour literal: hex `#…`, `rgb(`, `rgba(`, `hsl(`, `hsla(`, or a named colour other than `transparent` or `currentColor` as a value of a colour property;
- a `px`, `rem` or `em` length other than the R5 allowances;
- an inline `style=` in a `.tsx` file.

The worker proves the scanner by describing one observed failure in the delivery notes. The offending line is not committed.

## Deviations
None.
