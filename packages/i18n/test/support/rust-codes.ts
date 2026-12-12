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

interface Parsed {
  readonly tokens: readonly Token[];
  readonly constants: ReadonlyMap<string, string>;
  readonly helpers: ReadonlyMap<string, number>;
  readonly owned: ReadonlyMap<string, number>;
}

const WORD = /'?[A-Za-z0-9_]+/y;
const RAW_STRING = /b?r(#*)"/y;
const CHAR = /'(?:\\.[^']*|[^\\'])'/y;
const MULTI_PUNCT = ["::", "=>", "->"];
const OPENERS: Record<string, string> = { "(": ")", "[": "]", "{": "}" };
const CFG_TEST = ["#", "[", "cfg", "(", "test", ")", "]"];
const CONSTANT_NAME = /^[A-Z][A-Z0-9_]*$/;
const CODE_SHAPE = /^[a-z][a-z0-9_]*$/;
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

function nextPunct(tokens: readonly Token[], from: number, value: string): number {
  let index = from;
  while (index < tokens.length && !isPunct(tokens[index], value)) index += 1;
  return index;
}

function strTypeEnd(tokens: readonly Token[], at: number): number {
  if (!isPunct(tokens[at], "&")) return -1;
  const next = isIdent(tokens[at + 1], "'static") ? at + 2 : at + 1;
  return isIdent(tokens[next], "str") ? next + 1 : -1;
}

function constants(tokens: readonly Token[]): Map<string, string> {
  const found = new Map<string, string>();
  tokens.forEach((token, index) => {
    const name = tokens[index + 1] as Token;
    const typeEnd = strTypeEnd(tokens, index + 3);
    const value = tokens[typeEnd + 1];
    const typed = isIdent(token, "const") && isPunct(tokens[index + 2], ":") && typeEnd !== -1;
    if (typed && isPunct(tokens[typeEnd], "=") && value?.kind === "str") found.set(name.value, value.value);
  });
  return found;
}

function specTypes(tokens: readonly Token[]): Set<string> {
  const found = new Set<string>();
  tokens.forEach((token, index) => {
    const name = tokens[index + 1] as Token;
    if (!isIdent(token, "type") || !isPunct(tokens[index + 2], "=") || !isPunct(tokens[index + 3], "(")) return;
    const parts = splitArguments(tokens, index + 3);
    const allStr = parts.every((part) => strTypeEnd(part, 0) === part.length);
    if (parts.length === 3 && allStr) found.add(name.value);
  });
  return found;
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

function ownerOf(tokens: readonly Token[], fnIndex: number): string | undefined {
  const open = enclosingOpen(tokens, fnIndex - 1);
  let index = open - 1;
  let depth = 0;
  while (index > 0 && (depth > 0 || isPunct(tokens[index], ">"))) {
    if (isPunct(tokens[index], ">")) depth += 1;
    if (isPunct(tokens[index], "<")) depth -= 1;
    index -= 1;
  }
  return open === -1 ? undefined : tokens[index]?.value;
}

interface Helper {
  readonly name: string;
  readonly owner: string | undefined;
  readonly position: number;
}

function helpers(tokens: readonly Token[]): Helper[] {
  return tokens.flatMap((token, index) => {
    if (!isIdent(token, "fn")) return [];
    const params = splitArguments(tokens, nextPunct(tokens, index, "(")).filter((param) =>
      param.some((part) => isPunct(part, ":")),
    );
    const position = params.findIndex(
      (param) => isIdent(param[0], "code") && isPunct(param[1], ":") && strTypeEnd(param, 2) === param.length,
    );
    const name = (tokens[index + 1] as Token).value;
    return position === -1 ? [] : [{ name, owner: ownerOf(tokens, index), position }];
  });
}

function parseFile(source: string): Parsed {
  const tokens = withoutTestItems(tokenize(source));
  const found = helpers(tokens);
  const owned = found.flatMap((helper) =>
    helper.owner ? [[`${helper.owner}::${helper.name}`, helper.position] as const] : [],
  );
  return {
    tokens,
    constants: constants(tokens),
    helpers: new Map(found.map((helper) => [helper.name, helper.position])),
    owned: new Map(owned),
  };
}

class Resolver {
  private readonly global = new Map<string, Set<string>>();

  constructor(files: readonly Parsed[]) {
    for (const file of files) {
      for (const [name, value] of file.constants) {
        this.global.set(name, (this.global.get(name) ?? new Set<string>()).add(value));
      }
    }
  }

  values(file: Parsed, expression: readonly Token[], start: number): string[] {
    const first = expression[start];
    if (first?.kind === "str") return [first.value];
    let index = start;
    while (isPunct(expression[index + 1], "::")) index += 2;
    const name = expression[index];
    if (name?.kind !== "ident" || !CONSTANT_NAME.test(name.value)) return [];
    const local = file.constants.get(name.value);
    return local === undefined ? [...(this.global.get(name.value) ?? [])] : [local];
  }
}

function armValues(file: Parsed, resolver: Resolver, open: number): string[] {
  const end = closingIndex(file.tokens, open);
  return file.tokens
    .slice(open, end)
    .flatMap((token, at) => (isPunct(token, "=>") ? resolver.values(file, file.tokens, open + at + 1) : []));
}

function fieldCodes(file: Parsed, resolver: Resolver, index: number): string[] {
  const named = isIdent(file.tokens[index], "code") && isPunct(file.tokens[index + 1], ":");
  return named ? resolver.values(file, file.tokens, index + 2) : [];
}

function helperCodes(file: Parsed, resolver: Resolver, owned: ReadonlyMap<string, number>, index: number): string[] {
  const token = file.tokens[index] as Token;
  const path = isPunct(file.tokens[index - 1], "::") ? `${file.tokens[index - 2]?.value}::${token.value}` : "";
  const position = file.helpers.get(token.value) ?? owned.get(path);
  if (position === undefined || isIdent(file.tokens[index - 1], "fn")) return [];
  if (!isPunct(file.tokens[index + 1], "(")) return [];
  const argument = splitArguments(file.tokens, index + 1)[position] ?? [];
  return resolver.values(file, argument, 0);
}

function specCodes(file: Parsed, types: ReadonlySet<string>, index: number): string[] {
  const type = file.tokens[index + 3] as Token;
  if (!isIdent(file.tokens[index], "const") || !types.has(type.value)) return [];
  if (!isPunct(file.tokens[index + 4], "=") || !isPunct(file.tokens[index + 5], "(")) return [];
  const code = splitArguments(file.tokens, index + 5)[1]?.[0];
  return code?.kind === "str" ? [code.value] : [];
}

function codeMethodCodes(file: Parsed, resolver: Resolver, index: number): string[] {
  if (!isIdent(file.tokens[index], "fn") || !isIdent(file.tokens[index + 1], "code")) return [];
  const close = closingIndex(file.tokens, index + 2);
  const body = strTypeEnd(file.tokens, close + 2);
  if (!isPunct(file.tokens[close + 1], "->") || !isPunct(file.tokens[body], "{")) return [];
  return armValues(file, resolver, body).filter((code) => CODE_SHAPE.test(code));
}

function bindingCodes(file: Parsed, resolver: Resolver, index: number): string[] {
  const bound = isIdent(file.tokens[index], "let") && isIdent(file.tokens[index + 1], "code");
  if (!bound || !isPunct(file.tokens[index + 2], "=")) return [];
  if (!isIdent(file.tokens[index + 3], "match")) return resolver.values(file, file.tokens, index + 3);
  return armValues(file, resolver, nextPunct(file.tokens, index, "{"));
}

export function scanCodes(files: readonly RustFile[]): Set<string> {
  const parsed = files.map((file) => parseFile(file.source));
  const resolver = new Resolver(parsed);
  const types = new Set(parsed.flatMap((file) => [...specTypes(file.tokens)]));
  const owned = new Map(parsed.flatMap((file) => [...file.owned]));
  const codes = parsed.flatMap((file) =>
    file.tokens.flatMap((_, index) => [
      ...fieldCodes(file, resolver, index),
      ...helperCodes(file, resolver, owned, index),
      ...specCodes(file, types, index),
      ...codeMethodCodes(file, resolver, index),
      ...bindingCodes(file, resolver, index),
    ]),
  );
  return new Set(codes);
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
