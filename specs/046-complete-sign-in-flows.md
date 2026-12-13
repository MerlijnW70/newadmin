# 046: Sign-in flows reach an end state for every server answer

## Overview
A frontend audit found sign-in paths that dead-end or stay silent, although the backend answers correctly:

- **H1:** `formErrorFrom` (`packages/logic/src/form.ts`) returns nothing for 400, 404, 409 and 422 errors without field errors. Register then shows no message at all on `email_taken` or `slug_taken`.
- **H2:** an account with two-step verification cannot sign in. On the 202 challenge, `login.ts` throws a synthetic `mfa_required`; there is no step for a TOTP or recovery code.
- **H3:** `password_change_required` from the session and login answers is dropped, so a forced password change never happens.
- **M6:** the reset request shows "sent" on 429 and 5xx, so the user is told a mail went out when it did not. Those statuses reveal nothing about whether the account exists.
- **M7:** switching organization keeps the previous organization's cached queries.
- **L1:** the reset form clears both passwords even after a client-side validation error.
- **L2:** a failed sign-out is silent.
- **L3:** the consent page navigates to the server's `redirect_to` without a client-side scheme check.
- **L4:** the API client sends `credentials: "include"` on a same-origin app.
- **L5:** a 401 on any later query does not return the user to sign-in.

Principle: **every server answer to a sign-in action leads to a visible state** (signed in, next step, or a translated message). The UI stays minimal: the owner has their own design. Only logic, plain forms built from the existing primitives, and texts are added.

Ground rules, as before:
- Add nothing beyond what is listed.
- No file over 500 lines.
- No comments.
- No product name: never write the name of any other product in code, tests, commits or notes.
- Fictional test data only, emails `@example.com`.
- Every user-facing text in en and nl, through the existing i18n keys and types. No hard-coded strings in components.
- Components use only design tokens (the existing raw-value test stays green).

```lightjob-scope
packages/design-web/src/primitives/TextField.tsx
packages/logic/test/verify_email.test.tsx
packages/logic/src/meta.ts
packages/api-client/src/client.ts
packages/api-client/test/client.test.ts
packages/logic/src/form.ts
packages/logic/src/login.ts
packages/logic/src/mfa.ts
packages/logic/src/session.ts
packages/logic/src/password_reset.ts
packages/logic/src/password_change.ts
packages/logic/src/consent.ts
packages/logic/src/provider.tsx
packages/logic/src/index.ts
packages/logic/test/login.test.tsx
packages/logic/test/mfa.test.tsx
packages/logic/test/session.test.tsx
packages/logic/test/password_reset.test.tsx
packages/logic/test/password_change.test.tsx
packages/logic/test/register.test.tsx
packages/logic/test/consent.test.tsx
packages/logic/test/helpers.tsx
packages/design-web/src/auth/LoginForm.tsx
packages/design-web/src/auth/MfaForm.tsx
packages/design-web/src/auth/PasswordChangeForm.tsx
packages/design-web/src/shell/SignedIn.tsx
packages/design-web/src/index.ts
packages/design-web/test/login.test.tsx
packages/design-web/test/mfa.test.tsx
packages/design-web/test/password-change.test.tsx
packages/design-web/test/shell.test.tsx
apps/web/src/App.tsx
apps/web/src/AuthScreen.tsx
apps/web/test/app.test.tsx
packages/i18n/src/messages/en.ts
packages/i18n/src/messages/nl.ts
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

R1: Errors always surface (`form.ts`).
- `formErrorFrom` returns the error's `code` for every API error it does not handle specially, so a translated `error.<code>` is shown. It returns nothing only when every field error of the answer was mapped to a known field of the form.
- Network failures and statuses of 500 and above keep mapping to `unavailable`. 429 maps to `rate_limited`.
- An error code without an i18n key shows the generic `error.unknown_error` text, never a raw code. Use the existing key for that if there is one; otherwise add it.

R2: Two-step sign-in (`login.ts`, `mfa.ts`, `MfaForm.tsx`).
- The login view becomes a union: `{ step: "password" }` or `{ step: "mfa", ... }`. A 202 challenge answer moves to the `mfa` step and keeps the challenge, never the password.
- The `mfa` step posts the code to the existing MFA completion endpoint. It accepts a six-digit TOTP code, and through a visible switch a recovery code. On success the session query is updated as after a password sign-in. Wrong code, expired challenge and limit reached each show their translated error; an expired challenge returns to the password step.
- `MfaForm` is built only from the existing primitives (`TextField`, `Button`, `FormError`), with `autocomplete="one-time-code"` and `inputmode="numeric"` for the TOTP field.
- Passkey sign-in is out of scope here.

R3: Forced password change (`session.ts`, `password_change.ts`, `PasswordChangeForm.tsx`, `App.tsx`).
- `password_change_required` is part of the session state.
- When it is true, the app shows only the password-change screen (current password, new password, repeat), which uses the existing account password endpoint, with the same client-side checks as reset. On success the session is refetched, and the app continues normally.
- Sign-out stays available on that screen.

R4: Honest reset request (`password_reset.ts`).
- The request shows "sent" for 2xx and for the statuses that must not reveal whether an account exists (404 and 422), exactly as now.
- 429 shows `rate_limited`; 500 and above, and network failures, show `unavailable`. The test in `password_reset.test.tsx` that asserted the old behaviour changes accordingly.
- The confirm form clears only the repeat field after a client-side validation error, and both fields only after a successful reset.

R5: Session hygiene (`session.ts`, `provider.tsx`, `client.ts`).
- Switching organization removes every cached query except the session and meta queries, as sign-out already does for its own case.
- A 401 from any query or mutation sets the session to anonymous through one handler on the query and mutation caches, so the app returns to sign-in.
- A failed sign-out exposes its form error, and `SignedIn` shows it.
- The API client uses `credentials: "same-origin"`.

R6: Consent redirect check (`consent.ts`).
- Before navigating to `redirect_to`, the client checks that its protocol is `http:` or `https:`. Otherwise it shows `error.invalid_redirect` and does not navigate.

R7: Texts (en / nl), added only where missing:
- `mfa.title`: `Two-step verification` / `Verificatie in twee stappen`
- `mfa.code_label`: `Code from your authenticator app` / `Code uit je authenticator-app`
- `mfa.use_recovery`: `Use a recovery code instead` / `Gebruik een herstelcode`
- `mfa.recovery_label`: `Recovery code` / `Herstelcode`
- `mfa.submit`: `Verify` / `Verifiëren`
- `password_change.title`: `Choose a new password` / `Kies een nieuw wachtwoord`
- `password_change.required_notice`: `You need to change your password before you continue.` / `Je moet je wachtwoord wijzigen voordat je verdergaat.`
- `password_change.current_label`: `Current password` / `Huidig wachtwoord`
- `error.invalid_redirect`: `The app you are signing in to gave an invalid address.` / `De app waarbij je inlogt gaf een ongeldig adres op.`
- Reuse existing keys for the new-password, repeat and submit labels if they exist.

R8: Tests.
- `logic/test`: E1 to E6 at the logic level, against mocked API answers.
- `design-web/test`: `MfaForm` and `PasswordChangeForm` render with labels associated with their inputs and show their errors.
- `apps/web/test/app.test.tsx`: E3 end to end in the app shell.
- The api-client test asserts `credentials: "same-origin"`.

R9 (v2): Decisions.
- `TextField` takes an optional `inputMode` (`"numeric"`), used by the TOTP field.
- `verify_email.test.tsx` expects the code for an unhandled 409 (`conflict`), following R1.
- `META_KEY` is exported from `packages/logic/src/meta.ts` and reused in `session.ts`.
- A 401 maps to `invalid_credentials` only for code `unauthorized`; other 401 codes keep their own code. In the MFA step a 401 `unauthorized` means the challenge expired: the form returns to the password step and shows `error.unauthorized`.

## Edge cases

E1: Register conflict. Register answering 409 `email_taken` shows the `error.email_taken` text; `slug_taken` likewise. A 422 whose field errors all map to form fields shows them per field and no form error.

E2: Two-step sign-in. Password sign-in answering 202 shows the code step. A wrong code shows its error and stays on the step. A right code signs in. The recovery switch posts the recovery code instead. An expired challenge returns to the password step with its message.

E3: Forced change. A session with `password_change_required: true` shows only the change screen; after a successful change the normal shell appears.

E4: Reset request. 202 shows "sent"; 404 shows "sent"; 429 shows `rate_limited`; 503 shows `unavailable`.

E5: Organization switch. After switching, a query cached for the previous organization is gone; the session and meta queries remain.

E6: Expired session. A 401 from any query returns the app to the sign-in screen without a reload.

## Deviations
None.
