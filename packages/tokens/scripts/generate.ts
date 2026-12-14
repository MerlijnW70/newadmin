import { readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

type TokenValue = string | number | { readonly [key: string]: TokenValue };
type Group = { readonly [key: string]: TokenValue };

const COLOR_GROUP = "color";

interface Source {
  readonly [COLOR_GROUP]: Record<string, string>;
  readonly [group: string]: Group;
}

const SOURCE = "generated from tokens.json by scripts/generate.ts; do not edit";
const sourceUrl = new URL("../tokens.json", import.meta.url);
const cssUrl = new URL("../src/generated/tokens.css", import.meta.url);
const tsUrl = new URL("../src/generated/tokens.ts", import.meta.url);

export function sharedGroups(tokens: Source): Array<[string, Group]> {
  return Object.entries(tokens).filter(([group]) => group !== COLOR_GROUP);
}

function flatten(prefix: string, value: TokenValue): Array<[string, string]> {
  if (typeof value !== "object") return [[prefix, String(value)]];
  return Object.entries(value).flatMap(([key, inner]) => flatten(`${prefix}-${key}`, inner));
}

function union(keys: string[]): string {
  return keys.map((key) => JSON.stringify(key)).join(" | ");
}

function renderCss(tokens: Source): string {
  const entries = [
    ...flatten(COLOR_GROUP, tokens.color),
    ...sharedGroups(tokens).flatMap(([group, values]) => flatten(group, values)),
  ];
  return [
    `/* ${SOURCE} */`,
    ":root {",
    "  color-scheme: light;",
    ...entries.map(([name, value]) => `  --${name}: ${value};`),
    "}",
    "",
  ].join("\n");
}

function renderTs(tokens: Source): string {
  return [
    `// ${SOURCE}`,
    `export const tokens = ${JSON.stringify(tokens, null, 2)} as const;`,
    "",
    `export type ColorToken = ${union(Object.keys(tokens.color))};`,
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
