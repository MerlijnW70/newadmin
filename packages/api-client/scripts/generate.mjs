import { writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import openapiTS, { astToString } from "openapi-typescript";

const HEADER = "// generated from contract/openapi.json by scripts/generate.mjs; do not edit\n";
const contractUrl = new URL("../../../contract/openapi.json", import.meta.url);
const outputUrl = new URL("../src/generated/schema.d.ts", import.meta.url);

export async function render() {
  const ast = await openapiTS(contractUrl);
  return HEADER + astToString(ast, { formatOptions: { removeComments: true } });
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  await writeFile(outputUrl, await render());
}
