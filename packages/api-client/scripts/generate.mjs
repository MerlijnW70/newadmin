import { readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import openapiTS, { astToString } from "openapi-typescript";

const HEADER = "// generated from contract/openapi.json by scripts/generate.mjs; do not edit\n";
const contractUrl = new URL("../../../contract/openapi.json", import.meta.url);
const outputUrl = new URL("../src/generated/schema.d.ts", import.meta.url);
const limitsUrl = new URL("../src/generated/limits.ts", import.meta.url);
const LIMITED_FIELDS = [
  ["password", "password"],
  ["displayName", "display_name"],
  ["organizationName", "organization_name"],
];

export async function render() {
  const ast = await openapiTS(contractUrl);
  return HEADER + astToString(ast, { formatOptions: { removeComments: true } });
}

export function renderLimits(contractText = "") {
  const schema = JSON.parse(contractText)?.components?.schemas?.RegisterBody;
  const limitOf = (property = "") => {
    const field = schema?.properties?.[property];
    const min = field?.minLength;
    const max = field?.maxLength;
    if (!Number.isInteger(min) || !Number.isInteger(max)) {
      throw new Error(`RegisterBody.${property} has no minLength and maxLength`);
    }
    return `{ min: ${min}, max: ${max} }`;
  };
  const entries = LIMITED_FIELDS.map(([name, property]) => `  ${name}: ${limitOf(property)},\n`);
  return `export const LIMITS = {\n${entries.join("")}} as const;\n`;
}

export async function readContract() {
  return readFile(contractUrl, "utf8");
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  await writeFile(outputUrl, await render());
  await writeFile(limitsUrl, renderLimits(await readContract()));
}
