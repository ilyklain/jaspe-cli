#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorCategory {
    General,
    Usage,
    Config,
    NotFound,
    Process,
    Network,
    Plugin,
    Conflict,
    Cancelled,
}

impl ErrorCategory {
    pub fn exit_code(self) -> i32 {
        match self {
            ErrorCategory::General => 1,
            ErrorCategory::Usage => 2,
            ErrorCategory::Config => 3,
            ErrorCategory::NotFound => 4,
            ErrorCategory::Process => 5,
            ErrorCategory::Network => 6,
            ErrorCategory::Plugin => 7,
            ErrorCategory::Conflict => 8,
            ErrorCategory::Cancelled => 130,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ErrorCategory::General => "error",
            ErrorCategory::Usage => "usage error",
            ErrorCategory::Config => "configuration error",
            ErrorCategory::NotFound => "not found",
            ErrorCategory::Process => "process failed",
            ErrorCategory::Network => "network error",
            ErrorCategory::Plugin => "plugin error",
            ErrorCategory::Conflict => "conflict",
            ErrorCategory::Cancelled => "cancelled",
        }
    }
}

pub trait Diagnostic {
    fn category(&self) -> ErrorCategory;

    fn hint(&self) -> Option<String> {
        None
    }

    fn exit_code(&self) -> i32 {
        self.category().exit_code()
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct UsageError {
    pub message: String,
    pub hint: Option<String>,
}

impl UsageError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            hint: None,
        }
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

impl Diagnostic for UsageError {
    fn category(&self) -> ErrorCategory {
        ErrorCategory::Usage
    }

    fn hint(&self) -> Option<String> {
        self.hint.clone()
    }
}

#[derive(Debug, thiserror::Error)]
#[error("operation cancelled")]
pub struct Cancelled;

impl Diagnostic for Cancelled {
    fn category(&self) -> ErrorCategory {
        ErrorCategory::Cancelled
    }
}
