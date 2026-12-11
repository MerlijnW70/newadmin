import { describe, expect, it } from "vitest";
import viteConfig, { DEV_HOST, DEV_PORT, PROXIED_PATHS, REPO_ROOT } from "../vite.config.ts";
import { readEnv } from "../src/env.ts";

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
});
