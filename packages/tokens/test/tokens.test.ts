import { readFile } from "node:fs/promises";
import { describe, expect, expectTypeOf, it } from "vitest";
import { sharedGroups } from "../scripts/generate";
import { cssVar, tokens, type ColorToken, type ThemeName } from "../src/index";

const COLOR_KEYS = [
  "surface",
  "surface-raised",
  "surface-sunken",
  "text",
  "text-muted",
  "text-inverse",
  "border",
  "border-strong",
  "accent",
  "accent-hover",
  "accent-contrast",
  "danger",
  "danger-contrast",
  "success",
  "success-contrast",
  "warning",
  "warning-contrast",
  "focus",
];
const THEMES = ["light", "dark"] as const;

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

function colorDeclarations(theme: ThemeName): string[] {
  return Object.entries(tokens.color[theme]).map(([key, value]) => `--color-${key}: ${value};`);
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
  ] as const;
  return groups.flatMap(([prefix, group]) =>
    Object.entries(group).map(([key, value]) => `--${prefix}-${key}: ${value};`),
  );
}

describe("colour themes", () => {
  it.each(THEMES)("%s defines exactly the semantic colour keys", (theme) => {
    expect(Object.keys(tokens.color[theme])).toEqual(COLOR_KEYS);
  });

  it.each(THEMES)("%s uses lowercase 6-digit hex values", (theme) => {
    for (const value of Object.values(tokens.color[theme])) {
      expect(value).toMatch(/^#[0-9a-f]{6}$/);
    }
  });

  it("has exactly the light and dark themes", () => {
    expect(Object.keys(tokens.color)).toEqual(["light", "dark"]);
  });

  it("types theme names and colour tokens as unions", () => {
    expectTypeOf<ThemeName>().toEqualTypeOf<"light" | "dark">();
    expectTypeOf<ColorToken>().toEqualTypeOf<keyof (typeof tokens)["color"]["dark"]>();
    expectTypeOf<ColorToken>().toEqualTypeOf<keyof (typeof tokens)["color"]["light"]>();
  });
});

describe("tokens.css", async () => {
  const css = await readFile(new URL("../src/generated/tokens.css", import.meta.url), "utf8");

  it("declares light colours then every shared token under :root", () => {
    expect(section(css, ":root")).toEqual([...colorDeclarations("light"), ...sharedDeclarations()]);
  });

  it("declares only the dark colours under the dark theme attribute", () => {
    expect(section(css, ':root[data-theme="dark"]')).toEqual(colorDeclarations("dark"));
  });

  it("declares only the dark colours under the dark colour-scheme media query", () => {
    const media = css.slice(css.indexOf("@media (prefers-color-scheme: dark) {"));
    expect(media.length).toBeLessThan(css.length);
    expect(section(media, ':root:not([data-theme="light"])')).toEqual(colorDeclarations("dark"));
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
      ]),
    );
    expect(tokens.size).toEqual({ "content-narrow": "26rem", content: "72rem" });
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
    expectTypeOf(cssVar("size", "content-narrow")).toEqualTypeOf<"var(--size-content-narrow)">();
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
      color: { light: { text: "#000000" }, dark: { text: "#ffffff" } },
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
    expect(groups).toEqual(["space", "radius", "font", "shadow", "size"]);
    for (const group of groups) expect(css).toMatch(new RegExp(`^  --${group}-`, "m"));
  });
});
