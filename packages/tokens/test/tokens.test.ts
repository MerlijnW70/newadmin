import { readFile } from "node:fs/promises";
import { describe, expect, expectTypeOf, it } from "vitest";
import { render, sharedGroups } from "../scripts/generate";
import { contrastRatio } from "../src/contrast";
import { cssVar, tokens, type ColorToken } from "../src/index";
import * as api from "../src/index";
import * as generated from "../src/generated/tokens";

const PALETTE = {
  surface: "#f8fafc",
  "surface-raised": "#ffffff",
  "surface-sunken": "#f1f5f9",
  text: "#0f172a",
  "text-muted": "#64748b",
  "text-inverse": "#f8fafc",
  border: "#e2e8f0",
  "border-strong": "#64748b",
  accent: "#4f46e5",
  "accent-hover": "#4338ca",
  "accent-contrast": "#ffffff",
  danger: "#b91c1c",
  "danger-contrast": "#ffffff",
  success: "#15803d",
  "success-contrast": "#ffffff",
  warning: "#b45309",
  "warning-contrast": "#ffffff",
  focus: "#6366f1",
  discount: "#be123c",
  "discount-surface": "#fff1f2",
  optional: "#92400e",
  "optional-surface": "#fffbeb",
  selected: "#4f46e5",
  "selected-surface": "#eef2ff",
  "selected-contrast": "#ffffff",
  saving: "#047857",
  "saving-surface": "#ecfdf5",
};

function declarations(block: string): string[] {
  return block
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.startsWith("--"));
}

function section(css: string, selector: string): string[] {
  const start = css.indexOf(`${selector} {`);
  expect(start, selector).toBeGreaterThanOrEqual(0);
  return declarations(css.slice(start, css.indexOf("}", start)));
}

function colorDeclarations(): string[] {
  return Object.entries(tokens.color).map(([key, value]) => `--color-${key}: ${value};`);
}

function sharedDeclarations(): string[] {
  const groups = [
    ["space", tokens.space],
    ["radius", tokens.radius],
    ["font-family", tokens.font.family],
    ["font-size", tokens.font.size],
    ["font-weight", tokens.font.weight],
    ["font-leading", tokens.font.leading],
    ["shadow", tokens.shadow],
    ["size", tokens.size],
    ["breakpoint", tokens.breakpoint],
  ] as const;
  return groups.flatMap(([prefix, group]) =>
    Object.entries(group).map(([key, value]) => `--${prefix}-${key}: ${value};`),
  );
}

describe("colour tokens (R1, R2)", () => {
  it("hold the design palette directly, with no theme level", () => {
    expect(tokens.color).toEqual(PALETTE);
    expect(Object.keys(tokens.color)).toEqual(Object.keys(PALETTE));
  });

  it("use lowercase 6-digit hex values", () => {
    for (const value of Object.values(tokens.color)) {
      expect(value).toMatch(/^#[0-9a-f]{6}$/);
    }
  });

  it("type colour tokens as the union of the colour keys", () => {
    expectTypeOf<ColorToken>().toEqualTypeOf<keyof (typeof tokens)["color"]>();
    expectTypeOf<ColorToken>().toEqualTypeOf<keyof typeof PALETTE>();
  });

  it("export no theme concept", () => {
    expect(Object.keys(api).sort()).toEqual(["cssVar", "tokens"]);
    expect(Object.keys(generated)).toEqual(["tokens"]);
  });

  it("take the next darker shade where the design shade fails its contrast pair", () => {
    expect(contrastRatio("#cbd5e1", PALETTE["surface-raised"])).toBeLessThan(3);
    expect(contrastRatio("#94a3b8", PALETTE["surface-raised"])).toBeLessThan(3);
    expect(contrastRatio("#e11d48", PALETTE["discount-surface"])).toBeLessThan(4.5);
    expect(contrastRatio(PALETTE["text-muted"], PALETTE.surface)).toBeGreaterThanOrEqual(4.5);
  });
});

describe("tokens.css", async () => {
  const css = await readFile(new URL("../src/generated/tokens.css", import.meta.url), "utf8");

  it("declares the colours then every shared token under one :root block", () => {
    expect(section(css, ":root")).toEqual([...colorDeclarations(), ...sharedDeclarations()]);
    expect(css.match(/\{/g)).toHaveLength(1);
    expect(css.match(/\}/g)).toHaveLength(1);
  });

  it("declares every colour token exactly once", () => {
    for (const [key, value] of Object.entries(PALETTE)) {
      expect(css.match(new RegExp(`--color-${key}:`, "g")), key).toHaveLength(1);
      expect(css, key).toContain(`  --color-${key}: ${value};\n`);
    }
    expect(css.match(/--color-/g)).toHaveLength(Object.keys(PALETTE).length);
  });

  it("uses the shared scales from the source", () => {
    expect(sharedDeclarations()).toEqual(
      expect.arrayContaining([
        "--space-4: 1rem;",
        "--space-16: 4rem;",
        "--radius-md: 0.375rem;",
        "--font-size-sm: 0.875rem;",
        "--font-weight-bold: 650;",
        `--font-family-sans: ${tokens.font.family.sans};`,
        "--size-content-narrow: 26rem;",
        "--size-content: 72rem;",
        "--size-content-wide: 80rem;",
        "--radius-xl: 0.75rem;",
        "--size-line-qty: 10.25rem;",
        "--size-line-description-min: 11.25rem;",
        "--size-totals: 18.5rem;",
        "--breakpoint-wide: 70rem;",
      ]),
    );
    expect(tokens.size).toEqual({
      "content-narrow": "26rem",
      content: "72rem",
      "content-wide": "80rem",
      "line-qty": "10.25rem",
      "line-price": "8.125rem",
      "line-vat": "5rem",
      "line-net": "7.75rem",
      "line-action": "2.25rem",
      "line-description-min": "11.25rem",
      totals: "18.5rem",
    });
    expect(tokens.breakpoint).toEqual({ narrow: "48rem", wide: "70rem" });
    expect(Object.keys(tokens.radius)).toEqual(["none", "sm", "md", "lg", "xl", "full"]);
    expect(Object.keys(tokens.space)).toEqual(["0", "1", "2", "3", "4", "5", "6", "8", "10", "12", "16"]);
  });
});

describe("cssVar", () => {
  it("returns the CSS variable reference for a colour", () => {
    expect(cssVar("color", "text-muted")).toBe("var(--color-text-muted)");
  });

  it("returns references for the shared groups", () => {
    expect(cssVar("space", "4")).toBe("var(--space-4)");
    expect(cssVar("radius", "md")).toBe("var(--radius-md)");
    expect(cssVar("font", "size-sm")).toBe("var(--font-size-sm)");
    expect(cssVar("font", "family-sans")).toBe("var(--font-family-sans)");
    expect(cssVar("shadow", "sm")).toBe("var(--shadow-sm)");
  });

  it("returns references for the size group", () => {
    expect(cssVar("size", "content-narrow")).toBe("var(--size-content-narrow)");
    expect(cssVar("size", "content")).toBe("var(--size-content)");
    expect(cssVar("size", "content-wide")).toBe("var(--size-content-wide)");
    expectTypeOf(cssVar("size", "content-narrow")).toEqualTypeOf<"var(--size-content-narrow)">();
  });

  it("returns references for the line editor tokens", () => {
    expect(cssVar("radius", "xl")).toBe("var(--radius-xl)");
    expect(cssVar("size", "line-net")).toBe("var(--size-line-net)");
    expect(cssVar("breakpoint", "narrow")).toBe("var(--breakpoint-narrow)");
    expect(cssVar("color", "selected-contrast")).toBe("var(--color-selected-contrast)");
  });

  it("lists Inter first in the sans family, then the system stack", () => {
    expect(tokens.font.family.sans).toBe(
      'Inter, system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif',
    );
  });

  it("types the result as the exact reference", () => {
    expectTypeOf(cssVar("color", "text-muted")).toEqualTypeOf<"var(--color-text-muted)">();
  });

  it("rejects unknown groups and keys at compile time", () => {
    // @ts-expect-error
    cssVar("color", "nope");
    // @ts-expect-error
    cssVar("font", "size-huge");
    // @ts-expect-error
    cssVar("spacing", "4");
    // @ts-expect-error
    cssVar("size", "wide");
    // @ts-expect-error
    cssVar("font", "size");
  });
});


describe("shared groups", () => {
  it("are every top-level group except color, in source order", () => {
    const source = {
      zeta: { a: "1" },
      color: { text: "#000000" },
      alpha: { b: { c: "2" } },
    };
    expect(sharedGroups(source)).toEqual([
      ["zeta", { a: "1" }],
      ["alpha", { b: { c: "2" } }],
    ]);
  });

  it("each get CSS variables in tokens.css", async () => {
    const css = await readFile(new URL("../src/generated/tokens.css", import.meta.url), "utf8");
    const groups = sharedGroups(tokens).map(([group]) => group);
    expect(groups).toEqual(["space", "radius", "font", "shadow", "size", "breakpoint"]);
    for (const group of groups) expect(css).toMatch(new RegExp(`^  --${group}-`, "m"));
  });
});

describe("one light scheme (E1)", async () => {
  const css = await readFile(new URL("../src/generated/tokens.css", import.meta.url), "utf8");
  const ts = await readFile(new URL("../src/generated/tokens.ts", import.meta.url), "utf8");
  const LIGHT = "  color-scheme: light;";

  it("has no rule that depends on a colour-scheme preference or theme", () => {
    for (const text of [css, ts]) {
      expect(text).not.toMatch(/dark/i);
      expect(text).not.toContain("data-theme");
      expect(text).not.toContain("prefers-color-scheme");
      expect(text).not.toContain("@media");
      expect(text).not.toMatch(/theme/i);
    }
  });

  it("declares the light scheme once, first in :root", () => {
    expect(css.split("\n").slice(1, 3)).toEqual([":root {", LIGHT]);
    expect(css.match(/color-scheme/g)).toHaveLength(1);
  });

  it("makes the drift check fail when the scheme is removed", async () => {
    const { css: rendered } = await render();
    expect(rendered).toBe(css);
    const removed = css.replace(`${LIGHT}\n`, "");
    expect(removed.length).toBeLessThan(css.length);
    expect(removed).not.toBe(rendered);
  });
});
