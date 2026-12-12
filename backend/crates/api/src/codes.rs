use kernel::Code;

pub const NO_ACTIVE_ORGANIZATION: Code = Code::new("no_active_organization");
pub const SIGNUP_DISABLED: Code = Code::new("signup_disabled");
pub const INVALID_ID: Code = Code::new("invalid_id");
pub const ORGANIZATION_REQUIRED: Code = Code::new("organization_required");
pub const CSRF_FAILED: Code = Code::new("csrf_failed");
pub const IDEMPOTENCY_NOT_SUPPORTED: Code = Code::new("idempotency_not_supported");
pub const IDEMPOTENCY_KEY_INVALID: Code = Code::new("idempotency_key_invalid");
pub const IDEMPOTENCY_KEY_REUSED: Code = Code::new("idempotency_key_reused");
pub const IDEMPOTENCY_OUTCOME_UNKNOWN: Code = Code::new("idempotency_outcome_unknown");
pub const IDEMPOTENCY_REPLAY_UNAVAILABLE: Code = Code::new("idempotency_replay_unavailable");
pub const METHOD_NOT_ALLOWED: Code = Code::new("method_not_allowed");
pub const NOT_ACCEPTABLE: Code = Code::new("not_acceptable");
