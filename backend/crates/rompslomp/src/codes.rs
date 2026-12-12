use kernel::Code;

pub const SOURCE_TOO_LARGE: Code = Code::new("source_too_large");
pub const SOURCE_UNAVAILABLE: Code = Code::new("source_unavailable");
pub const SOURCE_RATE_LIMITED: Code = Code::new("source_rate_limited");
pub const SOURCE_AUTH_FAILED: Code = Code::new("source_auth_failed");
pub const SOURCE_PLAN_LIMIT: Code = Code::new("source_plan_limit");
pub const SOURCE_FORBIDDEN: Code = Code::new("source_forbidden");
pub const SOURCE_NOT_FOUND: Code = Code::new("source_not_found");
