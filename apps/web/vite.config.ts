import react from "@vitejs/plugin-react";
import { resolve } from "node:path";
import { defineConfig } from "vite";
import { readEnv } from "./src/env.ts";

export const REPO_ROOT = resolve(import.meta.dirname, "..", "..");
export const PROXIED_PATHS = ["/api", "/health", "/ready"] as const;

export default defineConfig(({ mode }) => {
  const env = readEnv(mode, REPO_ROOT);
  return {
    plugins: [react()],
    server: {
      host: "127.0.0.1",
      port: 5173,
      strictPort: true,
      proxy: Object.fromEntries(PROXIED_PATHS.map((path) => [path, env.APP_BACKEND_URL])),
    },
  };
});
