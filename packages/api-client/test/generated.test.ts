import { readFile } from "node:fs/promises";
import { expect, it } from "vitest";
import { render } from "../scripts/generate.mjs";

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
