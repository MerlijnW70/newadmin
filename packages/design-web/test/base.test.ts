import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const ROOT = join(import.meta.dirname, "..");
const css = readFileSync(join(ROOT, "src", "base.css"), "utf8");

function rules(text: string): Map<string, Map<string, string>> {
  const result = new Map<string, Map<string, string>>();
  for (const [, selectors = "", body = ""] of text.matchAll(/([^{}]+)\{([^}]*)\}/g)) {
    const declarations = body
      .split(";")
      .map((part) => part.trim())
      .filter((part) => part !== "")
      .map((part) => [part.slice(0, part.indexOf(":")).trim(), part.slice(part.indexOf(":") + 1).trim()] as const);
    for (const selector of selectors.split(",").map((part) => part.trim())) {
      result.set(selector, new Map([...(result.get(selector) ?? []), ...declarations]));
    }
  }
  return result;
}

describe("base.css (E2)", () => {
  const parsed = rules(css);

  it("styles only html, body and #root", () => {
    expect([...parsed.keys()].sort()).toEqual(["#root", "body", "html"]);
    expect(css).not.toMatch(/(^|[\s,{}])\.[a-z]/im);
  });

  it("removes the margin and fills the height on html and body", () => {
    for (const selector of ["html", "body"]) {
      expect(parsed.get(selector)?.get("margin"), selector).toBe("0");
      expect(parsed.get(selector)?.get("height"), selector).toBe("100%");
    }
  });

  it("paints the body from the tokens", () => {
    const body = parsed.get("body");
    expect(body?.get("background")).toBe("var(--color-surface)");
    expect(body?.get("color")).toBe("var(--color-text)");
    expect(body?.get("font-family")).toBe("var(--font-family-sans)");
    expect(body?.get("line-height")).toBe("var(--font-leading-normal)");
  });

  it("makes #root a full-height flex column", () => {
    expect(Object.fromEntries(parsed.get("#root") ?? [])).toEqual({
      display: "flex",
      "flex-direction": "column",
      "min-height": "100%",
    });
  });

  it("is exported as @app/design-web/base.css", () => {
    const manifest = JSON.parse(readFileSync(join(ROOT, "package.json"), "utf8"));
    expect(manifest.exports["./base.css"]).toBe("./src/base.css");
    const resolved = createRequire(import.meta.url).resolve("@app/design-web/base.css");
    expect(readFileSync(resolved, "utf8")).toBe(css);
  });
});
