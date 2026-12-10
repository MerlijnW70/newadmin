import { afterEach, describe, expect, it, vi } from "vitest";
import { readBrowserCsrfToken, readCsrfCookie } from "../src/csrf";

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("readCsrfCookie", () => {
  it("prefers __Host-csrf over csrf", () => {
    expect(readCsrfCookie("a=1; __Host-csrf=X; csrf=Y")).toBe("X");
  });

  it("keeps the first occurrence of a name", () => {
    expect(readCsrfCookie("csrf=Y; csrf=Z")).toBe("Y");
  });

  it("ignores malformed pairs", () => {
    expect(readCsrfCookie("garbage; =; csrf")).toBeUndefined();
  });

  it("returns undefined for an empty string", () => {
    expect(readCsrfCookie("")).toBeUndefined();
  });

  it("falls back to csrf when __Host-csrf is absent", () => {
    expect(readCsrfCookie("a=1; csrf=Y")).toBe("Y");
  });

  it("reads __Host-csrf when it is the only token", () => {
    expect(readCsrfCookie("__Host-csrf=X")).toBe("X");
  });

  it("skips empty values and empty names", () => {
    expect(readCsrfCookie("csrf=; =Q; csrf=Y")).toBe("Y");
  });

  it("trims whitespace around names and values", () => {
    expect(readCsrfCookie("  csrf =  Y  ")).toBe("Y");
  });

  it("keeps equals signs inside the value", () => {
    expect(readCsrfCookie("csrf=a=b")).toBe("a=b");
  });
});

describe("readBrowserCsrfToken", () => {
  it("returns undefined without a document", () => {
    expect(readBrowserCsrfToken()).toBeUndefined();
  });

  it("reads document.cookie when a document exists", () => {
    vi.stubGlobal("document", { cookie: "csrf=Y; __Host-csrf=X" });

    expect(readBrowserCsrfToken()).toBe("X");
  });
});
