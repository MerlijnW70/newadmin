import { readFile } from "node:fs/promises";
import { expect, it } from "vitest";
import { readContract, render, renderLimits } from "../scripts/generate.mjs";
import { LIMITS } from "../src/index";

const HEADER = "// generated from contract/openapi.json by scripts/generate.mjs; do not edit\n";

it("matches the checked-in generated schema byte for byte", async () => {
  const checkedIn = await readFile(new URL("../src/generated/schema.d.ts", import.meta.url));
  const rendered = Buffer.from(await render(), "utf8");

  expect(rendered.equals(checkedIn), "run pnpm --filter @app/api-client generate").toBe(true);
});

it("renders LF-only text with the fixed header and a trailing newline", async () => {
  const rendered = await render();

  expect(rendered.startsWith(HEADER)).toBe(true);
  expect(rendered.endsWith("}\n")).toBe(true);
  expect(rendered).not.toContain("\r");
  expect(rendered).not.toContain("/*");
});

it("matches the checked-in limits from the contract", async () => {
  const checkedIn = await readFile(new URL("../src/generated/limits.ts", import.meta.url), "utf8");

  expect(checkedIn, "run pnpm --filter @app/api-client generate").toBe(renderLimits(await readContract()));
  expect(LIMITS).toEqual({
    password: { min: 12, max: 128 },
    displayName: { min: 1, max: 120 },
    organizationName: { min: 1, max: 120 },
  });
});

it("refuses a contract without the register limits", () => {
  const contract = (password: object) => JSON.stringify({ components: { schemas: { RegisterBody: { properties: { password } } } } });

  expect(() => renderLimits(contract({ minLength: 12 }))).toThrow("RegisterBody.password has no minLength and maxLength");
  expect(() => renderLimits(contract({ maxLength: 128 }))).toThrow("RegisterBody.password");
  expect(() => renderLimits(contract({ minLength: 12, maxLength: 128 }))).toThrow("RegisterBody.display_name");
  expect(() => renderLimits("{}")).toThrow("RegisterBody.password");
});
