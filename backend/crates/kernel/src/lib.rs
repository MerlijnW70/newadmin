pub mod code;
pub mod codes;
pub mod contact;
pub mod date;
pub mod email;
pub mod error;
pub mod format;
pub mod iban;
pub mod ids;
pub mod locale;
pub mod money;
pub mod page;
pub mod permissions;
pub mod xml_path;

pub use code::Code;
pub use error::{AppError, FieldError};
pub use ids::{MembershipRole, TenantId, UserId};
pub use locale::Locale;
pub use permissions::{Actor, ActorKind, Permission, role_allows};

pub type AppResult<T> = Result<T, AppError>;
