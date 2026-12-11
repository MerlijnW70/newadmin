import { existsSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it, vi } from "vitest";
import { readEnv } from "../src/env.ts";
import viteConfig, { DEV_HOST, DEV_PORT, PROXIED_PATHS, REPO_ROOT } from "../vite.config.ts";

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
      proxy: { "/api": backend, "/health": backend, "/ready": backend },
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
    expect(PROXIED_PATHS).toEqual(["/api", "/health", "/ready"]);
    expect(config.server?.proxy).toEqual({
      "/api": "http://127.0.0.1:9999",
      "/health": "http://127.0.0.1:9999",
      "/ready": "http://127.0.0.1:9999",
    });
    expect(config.plugins).toHaveLength(1);
    expect(existsSync(join(REPO_ROOT, "app.toml"))).toBe(true);
  });
});
