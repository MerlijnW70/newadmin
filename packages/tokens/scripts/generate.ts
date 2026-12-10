import { readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

type TokenValue = string | number | { readonly [key: string]: TokenValue };
type Group = { readonly [key: string]: TokenValue };

type Themes = { readonly light: Record<string, string>; readonly dark: Record<string, string> };

const THEMED_GROUP = "color";

interface Source {
  readonly [THEMED_GROUP]: Themes;
  readonly [group: string]: Group;
}

const SOURCE = "generated from tokens.json by scripts/generate.ts; do not edit";
const sourceUrl = new URL("../tokens.json", import.meta.url);
const cssUrl = new URL("../src/generated/tokens.css", import.meta.url);
const tsUrl = new URL("../src/generated/tokens.ts", import.meta.url);

export function sharedGroups(tokens: Source): Array<[string, Group]> {
  return Object.entries(tokens).filter(([group]) => group !== THEMED_GROUP);
}

function flatten(prefix: string, value: TokenValue): Array<[string, string]> {
  if (typeof value !== "object") return [[prefix, String(value)]];
  return Object.entries(value).flatMap(([key, inner]) => flatten(`${prefix}-${key}`, inner));
}

export function colorScheme(theme: string): "light" | "dark" {
  return theme === "dark" ? "dark" : "light";
}

function themeBlock(
  tokens: Source,
  theme: keyof Themes,
  selector: string,
  extra: Array<[string, string]>,
  indent: string,
): string {
  const entries = [...flatten("color", tokens.color[theme]), ...extra];
  const lines = entries.map(([name, value]) => `${indent}  --${name}: ${value};`);
  const scheme = `${indent}  color-scheme: ${colorScheme(theme)};`;
  return [`${indent}${selector} {`, scheme, ...lines, `${indent}}`].join("\n");
}

function union(keys: string[]): string {
  return keys.map((key) => JSON.stringify(key)).join(" | ");
}

function renderCss(tokens: Source): string {
  const shared = sharedGroups(tokens).flatMap(([group, values]) => flatten(group, values));
  return [
    `/* ${SOURCE} */`,
    themeBlock(tokens, "light", ":root", shared, ""),
    "",
    themeBlock(tokens, "dark", ':root[data-theme="dark"]', [], ""),
    "",
    "@media (prefers-color-scheme: dark) {",
    themeBlock(tokens, "dark", ':root:not([data-theme="light"])', [], "  "),
    "}",
    "",
  ].join("\n");
}

function renderTs(tokens: Source): string {
  return [
    `// ${SOURCE}`,
    `export const tokens = ${JSON.stringify(tokens, null, 2)} as const;`,
    "",
    `export type ThemeName = ${union(Object.keys(tokens.color))};`,
    "",
    `export type ColorToken = ${union(Object.keys(tokens.color.light))};`,
    "",
  ].join("\n");
}

export async function render(): Promise<{ css: string; ts: string }> {
  const tokens: Source = JSON.parse(await readFile(sourceUrl, "utf8"));
  return { css: renderCss(tokens), ts: renderTs(tokens) };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const { css, ts } = await render();
  await writeFile(cssUrl, css);
  await writeFile(tsUrl, ts);
}
