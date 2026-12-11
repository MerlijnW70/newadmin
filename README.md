# App (working name in `app.toml`)

An AI-first admin app for quotes, invoices and clients. It has a Rust backend, a web front end with interchangeable designs, and a native mobile app planned for later.

- The architecture and its decisions are in `docs/ARCHITECTURE.md`.
- Each feature has a spec in `specs/`. All code is built through Lightjob jobs.
- The product name lives only in `app.toml`.

## Run locally

1. `docker compose -f infra/docker-compose.yml up -d`
2. Copy `.env.example` to `.env`
3. `cargo run --manifest-path backend/Cargo.toml -p server`
4. `pnpm install`
5. `pnpm --filter @app/web dev`
6. Open `http://localhost:5180`
