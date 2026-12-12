import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { assertedCodes, readCrateFiles, scanCodes, tokenize } from "./rust-codes";

const CRATES = fileURLToPath(new URL("../fixtures/crates", import.meta.url));

const SCANNED = [
  "after_test_items",
  "after_traps",
  "local_constant",
  "multiline_call",
  "nested_file",
  "qualified_path",
  "shared_across_crates",
];

function scanSource(source: string): string[] {
  return [...scanCodes([{ path: "lib.rs", source }])].sort();
}

describe("tokenize", () => {
  it("splits paths, arrows, lifetimes, numbers and strings", () => {
    const source = `a::B => c -> &'static str 42 "s\\"q" r#"raw "x""# '"' x`;
    expect(tokenize(source)).toEqual([
      { kind: "ident", value: "a" },
      { kind: "punct", value: "::" },
      { kind: "ident", value: "B" },
      { kind: "punct", value: "=>" },
      { kind: "ident", value: "c" },
      { kind: "punct", value: "->" },
      { kind: "punct", value: "&" },
      { kind: "ident", value: "'static" },
      { kind: "ident", value: "str" },
      { kind: "ident", value: "42" },
      { kind: "str", value: 's\\"q' },
      { kind: "str", value: 'raw "x"' },
      { kind: "ident", value: "x" },
    ]);
  });

  it("drops comments and character literals", () => {
    const source = "a // \"line\"\nb /* \"block\" */ c '\\'' '\\u{1F600}' 'x' d";
    expect(tokenize(source)).toEqual(["a", "b", "c", "d"].map((value) => ({ kind: "ident", value })));
  });

  it("reads byte and raw byte strings", () => {
    expect(tokenize(`b"bytes" br"raw"`)).toEqual([
      { kind: "ident", value: "b" },
      { kind: "str", value: "bytes" },
      { kind: "str", value: "raw" },
    ]);
  });

  it("keeps a single punctuation mark", () => {
    expect(tokenize("{:}")).toEqual(["{", ":", "}"].map((value) => ({ kind: "punct", value })));
  });

  it("ends an unterminated comment at the end of the source", () => {
    expect(tokenize("a /* open")).toEqual([{ kind: "ident", value: "a" }]);
    expect(tokenize("a // open")).toEqual([{ kind: "ident", value: "a" }]);
    expect(tokenize(`a r#"open`)).toEqual([
      { kind: "ident", value: "a" },
      { kind: "str", value: "open" },
    ]);
    expect(tokenize(`a "open`)).toEqual([
      { kind: "ident", value: "a" },
      { kind: "str", value: "open" },
    ]);
  });
});

describe("scanCodes", () => {
  it("collects every Code::new literal in the fixture crates and nothing else", () => {
    expect([...scanCodes(readCrateFiles(CRATES, "src"))].sort()).toEqual(SCANNED);
  });

  it("reads the literal of a Code::new call, with or without a path or a trailing comma", () => {
    expect(scanSource('pub const A: Code = Code::new("plain_call");')).toEqual(["plain_call"]);
    expect(scanSource('pub const A: kernel::Code = kernel::Code::new("path_call");')).toEqual(["path_call"]);
    expect(scanSource('pub const A: Code = Code::new(\n    "comma_call",\n);')).toEqual(["comma_call"]);
  });

  it("ignores every other way a string can appear", () => {
    const source = `AppError::Gone { code: "variant_literal" }
      FieldError { field: "a".into(), code: "field_literal", message: m }
      const OLD: &str = "str_constant";
      Code::from("from_call"); Other::new("other_new"); Code::new(NAME); Code::new("two", "args");
      Code::new; Code::new("unclosed"; code::new("lowercase_path"); Code::build("build_call");
      Code::new["index_call"]; Code:new("single_colon");`;
    expect(scanSource(source)).toEqual([]);
  });

  it("skips test modules and items marked cfg(test)", () => {
    const source = `#[cfg(test)] mod tests { const A: Code = Code::new("in_tests"); }
      #[cfg(not(test))] const B: Code = Code::new("not_test");
      #[cfg(test)] fn probe(x: [u8; 2]) -> Code { Code::new("probe_fn") }`;
    expect(scanSource(source)).toEqual(["not_test"]);
  });

  it("ignores calls inside comments and string literals", () => {
    const source = `const A: Code = Code::new("kept_code"); // Code::new("line_comment")
      /* Code::new("block_comment") */ let s = "Code::new(\\"quoted\\")"; let r = r#"Code::new("raw")"#;`;
    expect(scanSource(source)).toEqual(["kept_code"]);
  });

  it("gives a code declared in two crates one entry", () => {
    const codes = scanCodes(readCrateFiles(CRATES, "src"));
    expect([...codes].filter((code) => code === "shared_across_crates")).toHaveLength(1);
  });
});

describe("assertedCodes", () => {
  it("reads fails calls and codes in JSON error bodies", () => {
    expect([...assertedCodes(readCrateFiles(CRATES, "tests"))].sort()).toEqual([
      "error_object_code",
      "fails_multiline",
      "fails_second_argument",
      "field_error_code",
      "message_body_code",
    ]);
  });

  it("only reads the code key of an object", () => {
    const files = [{ path: "t.rs", source: 'json!({ "message": "m", "kind": "kind_value", "codes": "codes_value" })' }];
    expect([...assertedCodes(files)]).toEqual([]);
  });
});

describe("readCrateFiles", () => {
  it("reads the Rust files of every crate folder, nested ones included", () => {
    const names = readCrateFiles(CRATES, "src").map((file) => file.path.slice(CRATES.length + 1).replaceAll("\\", "/"));
    expect(names.sort()).toEqual(["alpha/src/lib.rs", "alpha/src/nested/codes.rs", "beta/src/lib.rs"]);
    expect(readCrateFiles(CRATES, "tests").map((file) => file.source.length > 0)).toEqual([true]);
  });
});
