pub mod error;
pub mod ids;

pub use error::{AppError, FieldError};
pub use ids::{MembershipRole, TenantId, UserId};

pub type AppResult<T> = Result<T, AppError>;
