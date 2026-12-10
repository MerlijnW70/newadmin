import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { LOCALES } from "../src/index";

const CONTRACT = fileURLToPath(new URL("../../../contract/openapi.json", import.meta.url));

function contractLocales(): Set<string> {
  const values: unknown = JSON.parse(readFileSync(CONTRACT, "utf8")).components.schemas.Locale.enum;
  if (!Array.isArray(values)) throw new Error("contract Locale schema has no enum");
  return new Set(values.map(String));
}

describe("contract locales", () => {
  it("match the registered locales as a set", () => {
    expect(contractLocales()).toEqual(new Set(LOCALES));
  });
});
