import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const MAX_LINES = 500;
const root = join(fileURLToPath(new URL(".", import.meta.url)), "..");
const backend = join(root, "backend");

function collect(dir, files) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.isDirectory()) {
      if (entry.name !== "target") collect(join(dir, entry.name), files);
    } else if (entry.isFile() && entry.name.endsWith(".rs")) {
      files.push(join(dir, entry.name));
    }
  }
  return files;
}

function countLines(text) {
  if (text.length === 0) return 0;
  const lines = text.split("\n").length;
  return text.endsWith("\n") ? lines - 1 : lines;
}

const files = collect(backend, []);
const oversized = files
  .map((file) => ({ file, lines: countLines(readFileSync(file, "utf8")) }))
  .filter(({ lines }) => lines > MAX_LINES);

for (const { file, lines } of oversized) {
  console.error(`${relative(root, file).split("\\").join("/")}: ${lines} lines (max ${MAX_LINES})`);
}
if (oversized.length > 0) {
  process.exit(1);
}
console.log(`check-file-size: ${files.length} Rust files checked, all within ${MAX_LINES} lines`);
