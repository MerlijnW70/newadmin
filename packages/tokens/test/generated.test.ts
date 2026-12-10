import { readFile } from "node:fs/promises";
import { expect, it } from "vitest";
import { render } from "../scripts/generate";

const HINT = "run pnpm --filter @app/tokens generate";

it("matches the checked-in tokens.css byte for byte", async () => {
  const checkedIn = await readFile(new URL("../src/generated/tokens.css", import.meta.url));
  const { css } = await render();

  expect(Buffer.from(css, "utf8").equals(checkedIn), HINT).toBe(true);
});

it("matches the checked-in tokens.ts byte for byte", async () => {
  const checkedIn = await readFile(new URL("../src/generated/tokens.ts", import.meta.url));
  const { ts } = await render();

  expect(Buffer.from(ts, "utf8").equals(checkedIn), HINT).toBe(true);
});

it("starts each file with the single header line", async () => {
  const { css, ts } = await render();

  expect(css.split("\n")[0]).toBe("/* generated from tokens.json by scripts/generate.ts; do not edit */");
  expect(ts.split("\n")[0]).toBe("// generated from tokens.json by scripts/generate.ts; do not edit");
  expect(css.match(/\/\*/g)).toHaveLength(1);
  expect(ts.match(/\/\//g)).toHaveLength(1);
});

it("renders LF-only text ending in a newline", async () => {
  const { css, ts } = await render();

  for (const text of [css, ts]) {
    expect(text).not.toContain("\r");
    expect(text.endsWith("\n")).toBe(true);
    expect(text.endsWith("\n\n")).toBe(false);
  }
});

it("renders byte-identical output on every run", async () => {
  expect(await render()).toEqual(await render());
});
