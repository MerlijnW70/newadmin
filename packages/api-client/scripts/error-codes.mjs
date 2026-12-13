import { writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

const scannerUrl = new URL("../../../tools/rust-codes.ts", import.meta.url);
const cratesDir = fileURLToPath(new URL("../../../backend/crates", import.meta.url));
const outputUrl = new URL("../src/generated/error-codes.ts", import.meta.url);
const { readCrateFiles, scanCodes } = await import(scannerUrl.href);

export function scannedCodes() {
  return [...scanCodes(readCrateFiles(cratesDir, "src"))].sort();
}

export function renderErrorCodes(codes = scannedCodes()) {
  const lines = codes.map((code) => `  ${JSON.stringify(code)},\n`).join("");
  return `export const ERROR_CODES = [\n${lines}] as const;\n\nexport type ErrorCode = (typeof ERROR_CODES)[number];\n`;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  await writeFile(outputUrl, renderErrorCodes());
}
