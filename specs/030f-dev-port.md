# 030f: Own Development Port on localhost

## Overview
The web dev server listens on `127.0.0.1:5173`. Another project on the same machine uses `localhost:5173` over IPv6 (`::1`). Browsers resolve `localhost` to `::1` first, so `http://localhost:5173` shows the other app.

Passkeys (030e) require the hostname `localhost`, because WebAuthn does not accept IP addresses as relying-party IDs. The web app therefore needs its **own port, served on the hostname `localhost`**. That port is **5180**, and it is strict: if the port is taken, startup fails instead of silently moving to another port.

Ground rules, as before:
- Add nothing beyond what is listed.
- No comments.

```lightjob-scope
apps/web/vite.config.ts
apps/web/test/vite-config.test.ts
apps/web/test/app.test.tsx
README.md
```

```lightjob-gate
pnpm install --frozen-lockfile
pnpm -r run typecheck
pnpm --filter @app/web run build
pnpm -r run test
node tools/check-file-size.mjs
```

## Requirements

R1: Dev server.
- In `vite.config.ts`, `server.host` is `"localhost"`, `server.port` is `5180` and `strictPort` stays `true`.
- Export the port as `DEV_PORT = 5180` and the host as `DEV_HOST = "localhost"`.
- The proxy setup is unchanged.

R2: Documentation.
- `README.md` says to open `http://localhost:5180`.
- `.env.example` is not changed here: 030e documents `APP_PUBLIC_ORIGIN` there, using `http://localhost:5180` as the development example.

R3: Test. `apps/web/test/vite-config.test.ts` asserts:
- `DEV_PORT === 5180` and `DEV_HOST === "localhost"`;
- the resolved config, from the default export called with `{ mode: "test" }`, has that host and port, `strictPort: true`, and the proxy entries for `PROXIED_PATHS`.

The existing dev-server test in `apps/web/test/app.test.tsx` ("serves on 127.0.0.1:5173 …") moves into `vite-config.test.ts` and is updated to R1, so all dev-server tests live in one file. `app.test.tsx` changes only by removing that test and any imports it alone used.

## Edge cases

E1: Port taken. With `strictPort: true`, Vite stops with an error when 5180 is in use, and does not pick another port. R3 asserts the flag.

## Deviations
None.
