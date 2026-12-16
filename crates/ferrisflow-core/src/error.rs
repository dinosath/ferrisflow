//! One error type for every front end; the REST server maps it to HTTP statuses.

/// Why a core operation failed.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    /// The record does not exist.
    #[error("{0}")]
    NotFound(String),
    /// The input failed validation and should be corrected by the caller.
    #[error("{0}")]
    Invalid(String),
    /// A workflow definition could not be parsed or compiled.
    #[error("{0}")]
    InvalidWorkflow(String),
    /// The action is not allowed on this record, such as deleting a built-in plugin.
    #[error("{0}")]
    Forbidden(String),
    /// The request clashes with existing data.
    #[error("{0}")]
    Conflict(String),
    /// The caller's input could not be processed.
    #[error("{0}")]
    Unprocessable(String),
    /// The input exceeds a size limit.
    #[error("{0}")]
    TooLarge(String),
    /// A required service is not configured.
    #[error("{0}")]
    Unavailable(String),
    /// A remote service failed or returned something unusable.
    #[error("{0}")]
    Upstream(String),
    /// Something failed that the caller cannot fix.
    #[error("{0}")]
    Internal(String),
}

impl From<sea_orm::DbErr> for CoreError {
    fn from(error: sea_orm::DbErr) -> Self {
        Self::Internal(error.to_string())
    }
}

impl From<validator::ValidationErrors> for CoreError {
    fn from(error: validator::ValidationErrors) -> Self {
        Self::Invalid(error.to_string())
    }
}

impl From<String> for CoreError {
    fn from(message: String) -> Self {
        Self::Internal(message)
    }
}

/// Result alias used across the core crate.
pub type CoreResult<T> = Result<T, CoreError>;
