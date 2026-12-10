pub mod error;

pub use error::{AppError, FieldError};

pub type AppResult<T> = Result<T, AppError>;
