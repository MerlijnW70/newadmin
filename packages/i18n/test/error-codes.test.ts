import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { LOCALES, messages } from "../src/index";
import { assertedCodes, readCrateFiles, scanCodes } from "./support/rust-codes";

const CRATES = fileURLToPath(new URL("../../../backend/crates", import.meta.url));
const INTERNAL = fileURLToPath(new URL("../../../tools/error-codes-internal.txt", import.meta.url));
const ENTRY = /^(\S+) # (\S.*)$/;

interface InternalList {
  readonly codes: ReadonlySet<string>;
  readonly invalid: readonly string[];
}

function parseInternal(text: string): InternalList {
  const lines = text.split("\n").map((line) => line.trim()).filter((line) => line !== "");
  const codes = lines.flatMap((line) => ENTRY.exec(line)?.[1] ?? []);
  return { codes: new Set(codes), invalid: lines.filter((line) => !ENTRY.test(line)) };
}

function uncovered(
  codes: ReadonlySet<string>,
  internal: ReadonlySet<string>,
  catalogs: readonly Readonly<Record<string, string>>[],
): string[] {
  const missing = (code: string) => catalogs.some((catalog) => !Object.hasOwn(catalog, `error.${code}`));
  return [...codes].filter((code) => !internal.has(code) && missing(code)).sort();
}

function stale(internal: ReadonlySet<string>, codes: ReadonlySet<string>): string[] {
  return [...internal].filter((code) => !codes.has(code)).sort();
}

const scanned = scanCodes(readCrateFiles(CRATES, "src"));
const internal = parseInternal(readFileSync(INTERNAL, "utf8"));

describe("internal list format", () => {
  it("reads one code with a reason per line and skips blank lines", () => {
    const list = parseInternal("probe_code # only tests send it\r\n\n  agent_code # only an MCP client sees it  \n");
    expect([...list.codes]).toEqual(["probe_code", "agent_code"]);
    expect(list.invalid).toEqual([]);
  });

  it("rejects an entry without a reason", () => {
    const list = parseInternal("bare_code\nempty_reason #\nspaced_reason #   \nglued#reason\nok_code # why");
    expect([...list.codes]).toEqual(["ok_code"]);
    expect(list.invalid).toEqual(["bare_code", "empty_reason #", "spaced_reason #", "glued#reason"]);
  });
});

describe("coverage rules", () => {
  const both = [{ "error.full": "Full" }, { "error.full": "Vol" }];

  it("needs the key in every locale unless the code is internal", () => {
    const codes = new Set(["full", "only_en", "internal_code", "none"]);
    const catalogs = [{ "error.full": "Full", "error.only_en": "Only" }, { "error.full": "Vol" }];
    expect(uncovered(codes, new Set(["internal_code"]), catalogs)).toEqual(["none", "only_en"]);
  });

  it("uses one error key for a code that is both top-level and a field error", () => {
    expect(uncovered(new Set(["full", "full"]), new Set(), both)).toEqual([]);
  });

  it("reports internal entries the scanner no longer finds", () => {
    expect(stale(new Set(["gone", "full"]), new Set(["full"]))).toEqual(["gone"]);
  });
});

describe("backend error codes", () => {
  it("scans the backend sources", () => {
    expect(scanned).toContain("validation_failed");
    expect(scanned).toContain("client_archived");
    expect(scanned).toContain("too_many_tiers");
  });

  it("sees the codes that only flow through lists and delivery failures", () => {
    for (const code of ["inbox_check_iban", "invalid_number", "mail_smtp_rejected", "peppol_not_registered", "missing_column"]) {
      expect(scanned).toContain(code);
    }
  });

  it("finds every code the backend tests assert", () => {
    const missed = [...assertedCodes(readCrateFiles(CRATES, "tests"))].filter((code) => !scanned.has(code));
    expect(missed).toEqual([]);
  });

  it("gives every code an NL and EN text unless it is internal", () => {
    const catalogs = LOCALES.map((locale) => messages[locale]);
    expect(catalogs).toHaveLength(2);
    expect(uncovered(scanned, internal.codes, catalogs)).toEqual([]);
  });

  it("keeps the internal list valid and current", () => {
    expect(internal.invalid).toEqual([]);
    expect(stale(internal.codes, scanned)).toEqual([]);
    expect(internal.codes.size).toBeGreaterThan(0);
  });
});
