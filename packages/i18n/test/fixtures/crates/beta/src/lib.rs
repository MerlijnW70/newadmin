use kernel::Code;

pub const SHARED: Code = Code::new("shared_across_crates");
pub const OWN: Code = Code::new(
    "multiline_call",
);
