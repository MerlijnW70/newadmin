import { readdirSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const SRC = join(import.meta.dirname, "..", "src");
const COLOR_LITERAL = /#[0-9a-f]{3,8}\b|\b(?:rgba?|hsla?)\(/i;
const LENGTH = /(?<![\w.-])-?(?:\d+(?:\.\d+)?|\.\d+)(?:px|rem|em)\b/gi;
const INLINE_STYLE = /\bstyle\s*=/;
const DECLARATION = /^\s*([a-z-]+)\s*:\s*([^;{]*?)\s*;?\s*$/i;
const VARIABLE = /var\(--([a-z0-9-]+)\)/gi;
const REFERENCE = /var\(\s*--([\w-]+)/gi;
const COLOR_PROPERTY = /color|background|border|outline|shadow|text-decoration/;
const BORDER_WIDTH_PROPERTY = /^border(?:-(?:top|right|bottom|left))?(?:-width)?$/;
const NON_COLOR_KEYWORDS = new Set(["transparent", "currentcolor", "none", "solid", "medium", "underline"]);

function tokenNames(): Set<string> {
  const css = readFileSync(createRequire(import.meta.url).resolve("@app/tokens/tokens.css"), "utf8");
  return new Set([...css.matchAll(/^\s*--([a-z0-9-]+):/gm)].map((match) => match[1] ?? ""));
}

function lengthAllowed(property: string, length: string): boolean {
  if (property === "outline-offset") return length.toLowerCase().endsWith("px");
  return BORDER_WIDTH_PROPERTY.test(property) && length === "1px";
}

function declarationProblems(property: string, value: string, tokens: ReadonlySet<string>): string[] {
  const problems: string[] = [];
  for (const [length] of value.matchAll(LENGTH)) {
    if (!lengthAllowed(property, length)) problems.push(`raw length ${length}`);
  }
  if (COLOR_PROPERTY.test(property)) {
    const words = value.replace(VARIABLE, " ").split(/[\s,]+/);
    for (const word of words.filter((part) => /^[a-z]+$/i.test(part))) {
      if (!NON_COLOR_KEYWORDS.has(word.toLowerCase())) problems.push(`named colour ${word}`);
    }
  }
  return problems;
}

function unknownTokens(line: string, tokens: ReadonlySet<string>): string[] {
  return [...line.matchAll(REFERENCE)]
    .map(([, name = ""]) => name)
    .filter((name) => !tokens.has(name))
    .map((name) => `unknown token --${name}`);
}

function lineProblems(file: string, line: string, tokens: ReadonlySet<string>): string[] {
  const problems: string[] = [];
  if (COLOR_LITERAL.test(line)) problems.push("colour literal");
  if (file.endsWith(".tsx")) {
    if (INLINE_STYLE.test(line)) problems.push("inline style");
    for (const [length] of line.matchAll(LENGTH)) problems.push(`raw length ${length}`);
    return problems;
  }
  problems.push(...unknownTokens(line, tokens));
  const declaration = DECLARATION.exec(line);
  if (declaration === null) return problems;
  return [...problems, ...declarationProblems(declaration[1] ?? "", declaration[2] ?? "", tokens)];
}

function scan(file: string, text: string, tokens: ReadonlySet<string>): string[] {
  return text
    .split("\n")
    .flatMap((line, index) => lineProblems(file, line, tokens).map((problem) => `${file}:${index + 1}: ${problem}`));
}

function scanned(path: string): boolean {
  return path.endsWith(".css") || path.endsWith(".tsx");
}

function sourceFiles(): string[] {
  return readdirSync(SRC, { recursive: true, encoding: "utf8" })
    .map((path) => path.replaceAll("\\", "/"))
    .filter(scanned)
    .sort();
}

const tokens = tokenNames();

describe("no raw values", () => {
  it("scans every module stylesheet and component", () => {
    expect(sourceFiles()).toEqual(
      expect.arrayContaining([
        "auth/AuthLayout.module.css",
        "auth/AuthLayout.tsx",
        "auth/Form.module.css",
        "auth/LoginForm.tsx",
        "auth/RegisterForm.tsx",
        "base.css",
        "primitives/Button.module.css",
        "primitives/Button.tsx",
        "primitives/FormError.module.css",
        "primitives/FormError.tsx",
        "primitives/TextField.module.css",
        "primitives/TextField.tsx",
        "shell/SignedIn.module.css",
        "shell/SignedIn.tsx",
        "shell/Splash.module.css",
        "shell/Splash.tsx",
      ]),
    );
    expect(sourceFiles().every(scanned)).toBe(true);
    expect(scanned("theme/plain.css")).toBe(true);
    expect(scanned("theme/plain.scss")).toBe(false);
    expect(scanned("theme/plain.ts")).toBe(false);
  });

  it("finds no raw values in the sources", () => {
    const problems = sourceFiles().flatMap((path) => scan(path, readFileSync(join(SRC, path), "utf8"), tokens));
    expect(problems).toEqual([]);
  });

  it("reads the token names", () => {
    expect(tokens.has("color-focus")).toBe(true);
    expect(tokens.has("space-4")).toBe(true);
    expect(tokens.has("shadow-md")).toBe(true);
    expect(tokens.has("size-content-narrow")).toBe(true);
    expect(tokens.has("size-content")).toBe(true);
    expect(tokens.has("size-content-wide")).toBe(true);
  });

  it("limits the auth card and the signed-in content to the size tokens", () => {
    const card = /\.card \{[^}]*\bwidth: 100%;[^}]*max-width: var\(--size-content-narrow\);/;
    expect(readFileSync(join(SRC, "auth/AuthLayout.module.css"), "utf8")).toMatch(card);
    const main = /\.main \{[^}]*\bwidth: 100%;[^}]*max-width: var\(--size-content-wide\);/;
    expect(readFileSync(join(SRC, "shell/SignedIn.module.css"), "utf8")).toMatch(main);
  });

  it("lets the screens fill #root without viewport units", () => {
    const screens = [
      ["auth/AuthLayout.module.css", "page"],
      ["shell/Splash.module.css", "splash"],
      ["shell/SignedIn.module.css", "shell"],
    ];
    for (const [path = "", name = ""] of screens) {
      const css = readFileSync(join(SRC, path), "utf8");
      const rule = /\{([^}]*)\}/.exec(css.slice(css.indexOf(`.${name} {`)))?.[1] ?? "";
      expect(rule, path).toMatch(/^  flex: 1;$/m);
      expect(rule, path).not.toMatch(/min-height/);
    }
    for (const path of sourceFiles()) {
      expect(readFileSync(join(SRC, path), "utf8"), path).not.toMatch(/\d(?:vh|dvh|svh|lvh)\b/);
    }
  });

  it("gives every interactive class a focus ring", () => {
    const rings = [
      ["primitives/TextField.module.css", "input"],
      ["primitives/Button.module.css", "button"],
      ["auth/Form.module.css", "switch"],
    ];
    for (const [path = "", name = ""] of rings) {
      const css = readFileSync(join(SRC, path), "utf8");
      const rule = new RegExp(`\\.${name}:focus-visible \\{[^}]*outline: [^;]*var\\(--color-focus\\)`);
      expect(css, path).toMatch(rule);
    }
  });
});

describe("scanner", () => {
  const css = (line: string) => scan("x.module.css", `.a {\n${line}\n}`, tokens);
  const tsx = (line: string) => scan("x.tsx", line, tokens);

  it("names the file and line of a problem", () => {
    expect(scan("a/b.module.css", ".a {\n  margin: 0;\n  color: #fff;\n}", tokens)).toEqual([
      "a/b.module.css:3: colour literal",
    ]);
  });

  it("rejects colour literals", () => {
    expect(css("  color: #1D4ED8;")).toEqual(["x.module.css:2: colour literal"]);
    expect(css("  background: rgb(0 0 0);")).toEqual(["x.module.css:2: colour literal"]);
    expect(css("  background: rgba(0, 0, 0, 0);")).toEqual(["x.module.css:2: colour literal"]);
    expect(css("  box-shadow: 0 0 0 hsl(0 0% 0%);")).toEqual(["x.module.css:2: colour literal"]);
    expect(css("  color: hsla(0, 0%, 0%, 0);")).toEqual(["x.module.css:2: colour literal"]);
    expect(tsx(`const accent = "#ff0000";`)).toEqual(["x.tsx:1: colour literal"]);
  });

  it("rejects named colours in colour properties", () => {
    expect(css("  color: red;")).toEqual(["x.module.css:2: named colour red"]);
    expect(css("  border-color: White;")).toEqual(["x.module.css:2: named colour White"]);
    expect(css("  border: 1px solid black;")).toEqual(["x.module.css:2: named colour black"]);
    expect(css("  outline: medium solid var(--color-focus), navy;")).toEqual(["x.module.css:2: named colour navy"]);
    expect(css("  text-decoration: underline red;")).toEqual(["x.module.css:2: named colour red"]);
  });

  it("rejects raw lengths outside the allowances", () => {
    expect(css("  padding: 8px;")).toEqual(["x.module.css:2: raw length 8px"]);
    expect(css("  font-size: 1.5rem;")).toEqual(["x.module.css:2: raw length 1.5rem"]);
    expect(css("  gap: .5em;")).toEqual(["x.module.css:2: raw length .5em"]);
    expect(css("  margin: -2PX;")).toEqual(["x.module.css:2: raw length -2PX"]);
    expect(css("  border: 2px solid var(--color-border);")).toEqual(["x.module.css:2: raw length 2px"]);
    expect(css("  border-radius: 1px;")).toEqual(["x.module.css:2: raw length 1px"]);
    expect(css("  outline: 1px solid var(--color-focus);")).toEqual(["x.module.css:2: raw length 1px"]);
    expect(css("  outline-offset: 1rem;")).toEqual(["x.module.css:2: raw length 1rem"]);
    expect(tsx(`<p title="12px" />`)).toEqual(["x.tsx:1: raw length 12px"]);
  });

  it("rejects inline styles in components", () => {
    expect(tsx("<div style={{ margin: 0 }} />")).toEqual(["x.tsx:1: inline style"]);
    expect(tsx("<div style = {styles} />")).toEqual(["x.tsx:1: inline style"]);
  });

  it("rejects variables that are not tokens", () => {
    expect(css("  color: var(--color-nope);")).toEqual(["x.module.css:2: unknown token --color-nope"]);
    expect(css("  padding: var(--space-4) var(--gap);")).toEqual(["x.module.css:2: unknown token --gap"]);
    expect(css("  max-width: var(--size-wide);")).toEqual(["x.module.css:2: unknown token --size-wide"]);
    expect(css("  max-width: 26rem;")).toEqual(["x.module.css:2: raw length 26rem"]);
  });

  it("rejects every reference to a token that tokens.css does not define", () => {
    expect(tokens.has("color-discount")).toBe(true);
    expect(tokens.has("color-discount-surface")).toBe(false);
    expect(css("  background: var(--color-discount-surface);")).toEqual([
      "x.module.css:2: unknown token --color-discount-surface",
    ]);
    expect(css("  background: var( --color-gone, var(--color-surface));")).toEqual([
      "x.module.css:2: unknown token --color-gone",
    ]);
    expect(css("  color: var(--color-gone, var(--color-old));")).toEqual([
      "x.module.css:2: unknown token --color-gone",
      "x.module.css:2: unknown token --color-old",
    ]);
    expect(scan("a/b.css", ".a {\n  box-shadow:\n    0 0 0 1px var(--color-ring),\n    var(--shadow-sm);\n}", tokens)).toEqual([
      "a/b.css:3: unknown token --color-ring",
    ]);
    expect(scan("a/b.css", "@media (min-width: 48rem) { .a { color: var(--color-gone); } }", tokens)).toEqual([
      "a/b.css:1: unknown token --color-gone",
    ]);
    expect(tsx("const name = \"var(--color-gone)\";")).toEqual([]);
    expect(css("  color: var(--color-discount);")).toEqual([]);
  });

  it("accepts tokens and the allowances", () => {
    const allowed = [
      "  color: var(--color-text);",
      "  border: 1px solid transparent;",
      "  border-top-width: 1px;",
      "  border-width: 1px;",
      "  border: 0;",
      "  outline: medium solid var(--color-focus);",
      "  outline-offset: 2px;",
      "  color: currentColor;",
      "  box-shadow: none;",
      "  text-decoration: underline;",
      "  margin: 0;",
      "  width: 100%;",
      "  display: flex;",
      "  min-height: auto;",
      "  box-sizing: border-box;",
      "  padding: var(--space-2) var(--space-3);",
      "  font-family: var(--font-family-sans);",
      "  max-width: var(--size-content-narrow);",
      "  max-width: var(--size-content);",
      ".item:focus-visible {",
    ];
    for (const line of allowed) expect(css(line), line).toEqual([]);
    expect(tsx(`<input className={styles.input} aria-describedby="item-hint" />`)).toEqual([]);
  });
});
