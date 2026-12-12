import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { assertedCodes, readCrateFiles, scanCodes, tokenize } from "./rust-codes";

const CRATES = fileURLToPath(new URL("../fixtures/crates", import.meta.url));

const SCANNED = [
  "after_test_items",
  "after_traps",
  "app_error_variant",
  "arm_constant",
  "binding_arm",
  "binding_literal",
  "code_method_arm",
  "duplicate_here",
  "duplicate_local",
  "helper_literal",
  "local_constant",
  "method_helper",
  "path_constant",
  "shared_constant",
  "shared_top_and_field",
  "spec_tuple",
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
  it("finds every construction form in the fixture crates and nothing else", () => {
    expect([...scanCodes(readCrateFiles(CRATES, "src"))].sort()).toEqual(SCANNED);
  });

  it("reads AppError variants and FieldError literals", () => {
    expect(scanSource('AppError::Gone { code: "gone_code" }')).toEqual(["gone_code"]);
    expect(scanSource('FieldError { field: "a".into(), code: "field_code", message: m }')).toEqual(["field_code"]);
  });

  it("resolves a constant to its literal, preferring the file's own constant", () => {
    const shared = { path: "a.rs", source: 'pub const TAKEN: &str = "taken_shared";' };
    const local = { path: "b.rs", source: 'const TAKEN: &str = "taken_local"; X { code: TAKEN }' };
    const user = { path: "c.rs", source: "X { code: crate::a::TAKEN }" };
    expect([...scanCodes([shared, local])]).toEqual(["taken_local"]);
    expect([...scanCodes([shared, user])]).toEqual(["taken_shared"]);
    expect(scanSource("X { code: UNKNOWN }")).toEqual([]);
  });

  it("reads the code of a validation spec tuple", () => {
    const source = `type Spec = (&'static str, &'static str, &'static str);
      const A: Spec = ("field", "spec_code", "Message");
      const B: Spec = (FIELD, CODE, MESSAGE);
      const C: Other = ("field", "other_code", "Message");`;
    expect(scanSource(source)).toEqual(["spec_code"]);
  });

  it("only treats a three-part string tuple as a spec type", () => {
    const four = `type Spec = (&'static str, &'static str, &'static str, &'static str);
      const A: Spec = ("field", "four_code", "Message", "Extra");`;
    const mixed = `type Spec = (&'static str, u8, &'static str);
      const A: Spec = ("field", "mixed_code", "Message");`;
    const plain = `type Spec = (&str, &str, &str);
      const A: Spec = ("field", "plain_code", "Message");`;
    const alias = `type Spec = Vec<u8>; const A: Spec = ("field", "alias_code", "Message");`;
    expect(scanSource(four)).toEqual([]);
    expect(scanSource(mixed)).toEqual([]);
    expect(scanSource(plain)).toEqual(["plain_code"]);
    expect(scanSource(alias)).toEqual([]);
  });

  it("reads the code argument of a helper and ignores other parameters", () => {
    const source = `fn bad(code: &'static str, message: &str) -> AppError { todo() }
      fn note(field: &str, label: &'static str) -> Note { todo() }
      fn owned(field: &str, code: String) -> Note { todo() }
      fn run() { bad("helper_code", "Message"); note("field", "label_value"); owned("f", "owned_value"); bad; }`;
    expect(scanSource(source)).toEqual(["helper_code"]);
  });

  it("reads a helper of a type or module called by its path from another file", () => {
    const owner = {
      path: "report.rs",
      source: `impl Report { pub fn new(kind: u8, field: &str, code: &str) -> Self { todo() } }
        impl<'a> Wrapper<'a> { pub fn make(code: &'static str) -> Self { todo() } }
        pub mod rules { pub fn refuse(code: &'static str) -> AppError { todo() } }
        pub fn loose(code: &'static str) -> AppError { todo() }`,
    };
    const caller = {
      path: "caller.rs",
      source: `fn run() { Report::new(1, "f", "owned_helper"); Other::new(1, "f", "other_owner");
        Wrapper::make("generic_owner"); rules::refuse("module_owner"); new(1, "f", "bare_new");
        loose("bare_loose"); Report::new; }`,
    };
    expect([...scanCodes([owner, caller])].sort()).toEqual(["generic_owner", "module_owner", "owned_helper"]);
  });

  it("only reads code arms from a code method that returns a string", () => {
    const source = `fn code(self) -> &'static str { match self { A => "arm_code", B => "Upper" } }
      fn code(self) -> u16 { match self { A => "number_arm" } }
      fn code(self) -> &'static str;
      fn code_of(self) -> &'static str { match self { A => "other_method" } }`;
    expect(scanSource(source)).toEqual(["arm_code"]);
  });

  it("reads a code bound with let", () => {
    const source = `let code = "let_literal"; let code = match e { A => "let_arm" };
      let other = "let_other";`;
    expect(scanSource(source)).toEqual(["let_arm", "let_literal"]);
  });

  it("skips test modules and items marked cfg(test)", () => {
    const source = `#[cfg(test)] mod tests { X { code: "in_tests" } }
      #[cfg(not(test))] fn real() { X { code: "not_test" } }
      #[cfg(test)] fn probe(x: [u8; 2]) -> u8 { X { code: "probe_fn" } }`;
    expect(scanSource(source)).toEqual(["not_test"]);
  });

  it("ignores codes inside comments", () => {
    const source = "X { code: \"kept_code\" } // X { code: \"line_comment\" }\n/* X { code: \"block_comment\" } */";
    expect(scanSource(source)).toEqual(["kept_code"]);
  });

  it("ignores strings that are not error codes", () => {
    const source = `const STATUS: &str = "open"; const HEADER: &str = "x-request-id";
      Row { status: STATUS, header: HEADER, tool: "documents.create" }
      fn label(self) -> &'static str { match self { A => "shown_label" } }`;
    expect(scanSource(source)).toEqual([]);
  });

  it("gives a code used both top-level and as a field error one entry", () => {
    const codes = scanCodes(readCrateFiles(CRATES, "src"));
    expect([...codes].filter((code) => code === "shared_top_and_field")).toHaveLength(1);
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
