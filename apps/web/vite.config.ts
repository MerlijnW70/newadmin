import react from "@vitejs/plugin-react";
import { resolve } from "node:path";
import { defineConfig } from "vite";
import { readEnv } from "./src/env.ts";

export const REPO_ROOT = resolve(import.meta.dirname, "..", "..");
export const PROXIED_PATHS = [
  "/api",
  "/health",
  "/ready",
  "/.well-known",
  "/oauth/authorize",
  "/oauth/register",
  "/oauth/token",
  "/oauth/revoke",
  "/mcp",
] as const;
export const DEV_HOST = "localhost";
export const DEV_PORT = 5180;

export default defineConfig(({ mode }) => {
  const env = readEnv(mode, REPO_ROOT);
  return {
    plugins: [react()],
    server: {
      host: DEV_HOST,
      port: DEV_PORT,
      strictPort: true,
      proxy: Object.fromEntries(PROXIED_PATHS.map((path) => [path, env.APP_BACKEND_URL])),
    },
  };
});
