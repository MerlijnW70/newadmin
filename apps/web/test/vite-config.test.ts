import { existsSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it, vi } from "vitest";
import { readEnv } from "../src/env.ts";
import viteConfig, { DEV_HOST, DEV_PORT, PROXIED_PATHS, REPO_ROOT } from "../vite.config.ts";

const EXPECTED_PATHS = [
  "/api",
  "/health",
  "/ready",
  "/.well-known",
  "/oauth/authorize",
  "/oauth/register",
  "/oauth/token",
  "/oauth/revoke",
  "/mcp",
];

function proxyMap(backend: string): Record<string, string> {
  return {
    "/api": backend,
    "/health": backend,
    "/ready": backend,
    "/.well-known": backend,
    "/oauth/authorize": backend,
    "/oauth/register": backend,
    "/oauth/token": backend,
    "/oauth/revoke": backend,
    "/mcp": backend,
  };
}

describe("vite config", () => {
  it("exports the dev host and port", () => {
    expect(DEV_PORT).toBe(5180);
    expect(DEV_HOST).toBe("localhost");
  });

  it("serves on the dev host and port, fails when the port is taken, and proxies the backend paths", async () => {
    const config = await viteConfig({ mode: "test", command: "serve" });
    const backend = readEnv("test", REPO_ROOT).APP_BACKEND_URL;
    expect(config.server).toEqual({
      host: "localhost",
      port: 5180,
      strictPort: true,
      proxy: proxyMap(backend),
    });
    expect(Object.keys(config.server?.proxy ?? {})).toEqual([...PROXIED_PATHS]);
  });

  it("serves on localhost:5180 and proxies the backend paths to APP_BACKEND_URL", async () => {
    vi.stubEnv("APP_BACKEND_URL", "http://127.0.0.1:9999");
    if (typeof viteConfig !== "function") throw new Error("vite.config.ts must export a config function");
    const config = await viteConfig({ mode: "development", command: "serve", isPreview: false, isSsrBuild: false });
    vi.unstubAllEnvs();
    expect(config.server?.host).toBe("localhost");
    expect(config.server?.port).toBe(5180);
    expect(config.server?.strictPort).toBe(true);
    expect(PROXIED_PATHS).toEqual(EXPECTED_PATHS);
    expect(config.server?.proxy).toEqual(proxyMap("http://127.0.0.1:9999"));
    expect(Object.keys(config.server?.proxy ?? {})).toEqual(EXPECTED_PATHS);
    expect(config.plugins).toHaveLength(1);
    expect(existsSync(join(REPO_ROOT, "app.toml"))).toBe(true);
  });

  it("leaves the consent page to the web app", () => {
    expect(PROXIED_PATHS).not.toContain("/oauth/consent");
    expect(PROXIED_PATHS).not.toContain("/oauth");
  });
});
