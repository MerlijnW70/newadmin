import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { LOCALES, messages } from "../src/index";

const CONTRACT = fileURLToPath(new URL("../../../contract/openapi.json", import.meta.url));

interface Family {
  readonly prefix: string;
  readonly schema: string;
  readonly nonValueKeys: readonly string[];
}

const FAMILIES: readonly Family[] = [
  { prefix: "inbox.status.", schema: "InboxStatus", nonValueKeys: [] },
  { prefix: "proposal.price_check.", schema: "PriceStatus", nonValueKeys: ["tiers_unchecked"] },
];

function contractEnum(schema: string): string[] {
  const values: unknown = JSON.parse(readFileSync(CONTRACT, "utf8")).components.schemas[schema]?.enum;
  if (!Array.isArray(values)) throw new Error(`contract schema ${schema} has no enum`);
  return values.map(String).sort();
}

function familyValues(keys: readonly string[], { prefix, nonValueKeys }: Family): string[] {
  return keys
    .filter((key) => key.startsWith(prefix))
    .map((key) => key.slice(prefix.length))
    .filter((value) => !nonValueKeys.includes(value))
    .sort();
}

describe.each(FAMILIES)("key family $prefix", (family) => {
  it.each(LOCALES)("names exactly the contract enum values in %s", (locale) => {
    const keys = Object.keys(messages[locale]);
    expect(familyValues(keys, family)).toEqual(contractEnum(family.schema));
  });

  it.each(LOCALES)("keeps its non-value keys in %s", (locale) => {
    for (const value of family.nonValueKeys) {
      expect(Object.hasOwn(messages[locale], `${family.prefix}${value}`)).toBe(true);
    }
  });
});

describe("familyValues", () => {
  it("strips the prefix, drops non-value keys and other families and sorts", () => {
    const family: Family = { prefix: "a.b.", schema: "X", nonValueKeys: ["note"] };
    expect(familyValues(["a.b.z", "a.b.note", "a.c.y", "x.a.b.w", "a.b.m"], family)).toEqual(["m", "z"]);
  });

  it("rejects a schema without an enum", () => {
    expect(() => contractEnum("Account")).toThrow(new Error("contract schema Account has no enum"));
    expect(() => contractEnum("NoSuchSchema")).toThrow(new Error("contract schema NoSuchSchema has no enum"));
  });
});
