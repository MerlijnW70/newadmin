import { existsSync, readdirSync, readFileSync } from "node:fs";
import { extname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const MAX_LINES = 500;
const root = join(fileURLToPath(new URL(".", import.meta.url)), "..");
const SKIPPED_DIRS = new Set(["node_modules", "target", "dist", "generated"]);
const RUST_EXTENSIONS = new Set([".rs"]);
const TS_EXTENSIONS = new Set([".ts", ".tsx", ".mjs", ".js"]);

function collect(dir, extensions, files) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.isDirectory()) {
      if (!SKIPPED_DIRS.has(entry.name)) collect(join(dir, entry.name), extensions, files);
    } else if (entry.isFile() && extensions.has(extname(entry.name))) {
      files.push(join(dir, entry.name));
    }
  }
  return files;
}

function collectAll(dirs, extensions) {
  const files = [];
  for (const dir of dirs.map((name) => join(root, name)).filter((path) => existsSync(path))) {
    collect(dir, extensions, files);
  }
  return files;
}

function countLines(text) {
  if (text.length === 0) return 0;
  const lines = text.split("\n").length;
  return text.endsWith("\n") ? lines - 1 : lines;
}

const rustFiles = collectAll(["backend"], RUST_EXTENSIONS);
const tsFiles = collectAll(["packages", "apps"], TS_EXTENSIONS);
const oversized = [...rustFiles, ...tsFiles]
  .map((file) => ({ file, lines: countLines(readFileSync(file, "utf8")) }))
  .filter(({ lines }) => lines > MAX_LINES);

for (const { file, lines } of oversized) {
  console.error(`${relative(root, file).split("\\").join("/")}: ${lines} lines (max ${MAX_LINES})`);
}
if (oversized.length > 0) {
  process.exit(1);
}
console.log(
  `check-file-size: ${rustFiles.length} Rust files and ${tsFiles.length} TS files checked, all within ${MAX_LINES} lines`,
);
