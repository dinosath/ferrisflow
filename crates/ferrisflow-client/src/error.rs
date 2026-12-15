/// What went wrong, in terms the UI can react to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// No valid session; show the sign-in screen.
    Unauthorized,
    NotFound,
    /// The input was rejected; the message says how to fix it.
    Invalid,
    /// The server or the network could not be reached.
    Unreachable,
    /// Anything else.
    Failed,
}

/// A failed backend call with a message fit to show the user.
#[derive(Clone, Debug, thiserror::Error)]
#[error("{message}")]
pub struct BackendError {
    kind: ErrorKind,
    message: String,
}

impl BackendError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }

    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn is_unauthorized(&self) -> bool {
        self.kind == ErrorKind::Unauthorized
    }
}
