import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

type Token =
  | { readonly kind: "str"; readonly value: string }
  | { readonly kind: "ident"; readonly value: string }
  | { readonly kind: "punct"; readonly value: string };

export interface RustFile {
  readonly path: string;
  readonly source: string;
}


const WORD = /'?[A-Za-z0-9_]+/y;
const RAW_STRING = /b?r(#*)"/y;
const CHAR = /'(?:\\.[^']*|[^\\'])'/y;
const MULTI_PUNCT = ["::", "=>", "->"];
const OPENERS: Record<string, string> = { "(": ")", "[": "]", "{": "}" };
const CFG_TEST = ["#", "[", "cfg", "(", "test", ")", "]"];
const ERROR_BODY_KEYS = new Set(["field", "message"]);

function matchAt(pattern: RegExp, source: string, at: number): RegExpExecArray | null {
  pattern.lastIndex = at;
  return pattern.exec(source);
}

function quotedEnd(source: string, at: number): number {
  let index = at;
  while (index < source.length && source[index] !== '"') index += source[index] === "\\" ? 2 : 1;
  return index;
}

function skipped(source: string, at: number): number {
  if (/\s/.test(source[at] ?? "")) return at + 1;
  const char = matchAt(CHAR, source, at);
  if (char) return at + char[0].length;
  const close = source.startsWith("//", at) ? "\n" : source.startsWith("/*", at) ? "*/" : undefined;
  if (close === undefined) return at;
  const end = source.indexOf(close, at + 2);
  return end === -1 ? source.length : end + close.length;
}

export function tokenize(source: string): Token[] {
  const tokens: Token[] = [];
  let index = 0;
  while (index < source.length) {
    const next = skipped(source, index);
    if (next !== index) {
      index = next;
      continue;
    }
    const raw = matchAt(RAW_STRING, source, index);
    if (raw) {
      const start = index + raw[0].length;
      const close = `"${raw[1]}`;
      const found = source.indexOf(close, start);
      const end = found === -1 ? source.length : found;
      tokens.push({ kind: "str", value: source.slice(start, end) });
      index = end + close.length;
    } else if (source[index] === '"') {
      const end = quotedEnd(source, index + 1);
      tokens.push({ kind: "str", value: source.slice(index + 1, end) });
      index = end + 1;
    } else {
      const word = matchAt(WORD, source, index)?.[0];
      const value = word ?? MULTI_PUNCT.find((punct) => source.startsWith(punct, index)) ?? source[index] ?? "";
      tokens.push({ kind: word ? "ident" : "punct", value });
      index += value.length;
    }
  }
  return tokens;
}

function isPunct(token: Token | undefined, value: string): boolean {
  return token?.kind === "punct" && token.value === value;
}

function isIdent(token: Token | undefined, value: string): boolean {
  return token?.kind === "ident" && token.value === value;
}

function closingIndex(tokens: readonly Token[], open: number): number {
  const stack: string[] = [];
  for (let index = open; index < tokens.length; index += 1) {
    const token = tokens[index];
    const closer = token?.kind === "punct" ? OPENERS[token.value] : undefined;
    if (closer) {
      stack.push(closer);
    } else if (isPunct(token, stack[stack.length - 1] ?? "")) {
      stack.pop();
      if (stack.length === 0) return index;
    }
  }
  return tokens.length;
}

function itemEnd(tokens: readonly Token[], start: number): number {
  let index = start;
  while (index < tokens.length && !isPunct(tokens[index], ";") && !isPunct(tokens[index], "{")) {
    index = isPunct(tokens[index], "(") || isPunct(tokens[index], "[") ? closingIndex(tokens, index) + 1 : index + 1;
  }
  return isPunct(tokens[index], "{") ? closingIndex(tokens, index) : index;
}

function withoutTestItems(tokens: readonly Token[]): Token[] {
  const kept: Token[] = [];
  let index = 0;
  while (index < tokens.length) {
    const cfgTest = CFG_TEST.every((value, offset) => tokens[index + offset]?.value === value);
    if (cfgTest) {
      index = itemEnd(tokens, index + CFG_TEST.length) + 1;
    } else {
      kept.push(tokens[index] as Token);
      index += 1;
    }
  }
  return kept;
}

function splitArguments(tokens: readonly Token[], open: number): Token[][] {
  const close = closingIndex(tokens, open);
  const groups: Token[][] = [[]];
  let index = open + 1;
  while (index < close) {
    const token = tokens[index] as Token;
    const end = token.kind === "punct" && OPENERS[token.value] ? closingIndex(tokens, index) : index;
    if (isPunct(token, ",")) groups.push([]);
    else groups[groups.length - 1]?.push(...tokens.slice(index, end + 1));
    index = end + 1;
  }
  return groups.filter((group) => group.length > 0);
}

function codeLiterals(tokens: readonly Token[]): string[] {
  return tokens.flatMap((token, index) => {
    const call = isIdent(token, "Code") && isPunct(tokens[index + 1], "::") && isIdent(tokens[index + 2], "new");
    const literal = tokens[index + 4];
    const close = isPunct(tokens[index + 5], ",") ? index + 6 : index + 5;
    const closed = isPunct(tokens[index + 3], "(") && isPunct(tokens[close], ")");
    return call && closed && literal?.kind === "str" ? [literal.value] : [];
  });
}

export function scanCodes(files: readonly RustFile[]): Set<string> {
  return new Set(files.flatMap((file) => codeLiterals(withoutTestItems(tokenize(file.source)))));
}

function enclosingOpen(tokens: readonly Token[], at: number): number {
  let depth = 0;
  for (let index = at; index >= 0; index -= 1) {
    const token = tokens[index] as Token;
    if (token.kind === "punct" && Object.values(OPENERS).includes(token.value)) depth += 1;
    if (token.kind === "punct" && OPENERS[token.value]) depth -= 1;
    if (depth < 0) return index;
  }
  return -1;
}

function isErrorBody(tokens: readonly Token[], open: number): boolean {
  const keys = splitArguments(tokens, open).map((entry) => entry[0]);
  const hasKey = keys.some((key) => key?.kind === "str" && ERROR_BODY_KEYS.has(key.value));
  const owner = tokens[open - 2];
  return hasKey || (isPunct(tokens[open - 1], ":") && owner?.kind === "str" && owner.value === "error");
}

function jsonCode(tokens: readonly Token[], index: number): string[] {
  const key = tokens[index] as Token;
  const value = tokens[index + 2];
  if (key.kind !== "str" || key.value !== "code" || !isPunct(tokens[index + 1], ":")) return [];
  if (value?.kind !== "str") return [];
  const open = enclosingOpen(tokens, index - 1);
  return isPunct(tokens[open], "{") && isErrorBody(tokens, open) ? [value.value] : [];
}

function failsCode(tokens: readonly Token[], index: number): string[] {
  const call = isPunct(tokens[index], ".") && isIdent(tokens[index + 1], "fails");
  if (!call || !isPunct(tokens[index + 2], "(")) return [];
  const code = splitArguments(tokens, index + 2)[1]?.[0];
  return code?.kind === "str" ? [code.value] : [];
}

export function assertedCodes(files: readonly RustFile[]): Set<string> {
  const codes = files.flatMap((file) => {
    const tokens = tokenize(file.source);
    return tokens.flatMap((_, index) => [...failsCode(tokens, index), ...jsonCode(tokens, index)]);
  });
  return new Set(codes);
}

function rustFilesIn(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) return rustFilesIn(path);
    return entry.name.endsWith(".rs") ? [path] : [];
  });
}

export function readCrateFiles(cratesDir: string, folder: "src" | "tests"): RustFile[] {
  const roots = readdirSync(cratesDir).map((name) => join(cratesDir, name, folder));
  return roots.filter((root) => existsSync(root)).flatMap(rustFilesIn).map((path) => ({ path, source: readFileSync(path, "utf8") }));
}
