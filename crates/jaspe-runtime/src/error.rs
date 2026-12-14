use std::path::PathBuf;

use jaspe_utils::fs::FsError;
use jaspe_utils::{Diagnostic, ErrorCategory};

#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    #[error("unknown task `{name}`")]
    UnknownTask {
        name: String,
        suggestion: Option<String>,
        available: Vec<String>,
    },
    #[error("task `{task}` failed with {detail}")]
    TaskFailed {
        task: String,
        detail: String,
        code: Option<i32>,
    },
    #[error("task `{task}` timed out after {seconds}s")]
    TimedOut { task: String, seconds: u64 },
    #[error("failed to start `{command}`: {source}")]
    Spawn {
        command: String,
        #[source]
        source: std::io::Error,
    },
    #[error("task `{task}` uses working directory `{cwd}`, which is not inside the project")]
    BadCwd { task: String, cwd: String },
    #[error("task `{task}` working directory `{}` does not exist", path.display())]
    MissingCwd { task: String, path: PathBuf },
    #[error("{}:{line}: {message}", path.display())]
    EnvFile {
        path: PathBuf,
        line: usize,
        message: String,
    },
    #[error("missing required environment variable(s): {}", .0.join(", "))]
    MissingRequired(Vec<String>),
    #[error("unknown environment profile `{name}`")]
    UnknownProfile {
        name: String,
        available: Vec<String>,
    },
    #[error("invalid environment assignment `{0}`; expected KEY=VALUE")]
    BadAssignment(String),
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Fs(#[from] FsError),
}

pub type RuntimeResult<T> = Result<T, RuntimeError>;

impl Diagnostic for RuntimeError {
    fn category(&self) -> ErrorCategory {
        match self {
            RuntimeError::UnknownTask { .. } | RuntimeError::UnknownProfile { .. } => {
                ErrorCategory::NotFound
            }
            RuntimeError::TaskFailed { .. }
            | RuntimeError::TimedOut { .. }
            | RuntimeError::Spawn { .. } => ErrorCategory::Process,
            RuntimeError::BadCwd { .. }
            | RuntimeError::MissingCwd { .. }
            | RuntimeError::EnvFile { .. }
            | RuntimeError::Invalid(_) => ErrorCategory::Config,
            RuntimeError::MissingRequired(_) | RuntimeError::BadAssignment(_) => {
                ErrorCategory::Usage
            }
            RuntimeError::Fs(inner) => inner.category(),
        }
    }

    fn hint(&self) -> Option<String> {
        match self {
            RuntimeError::UnknownTask {
                suggestion,
                available,
                ..
            } => Some(match suggestion {
                Some(name) => format!("did you mean `{name}`?"),
                None if available.is_empty() => {
                    "define tasks under [tasks.<name>] in jaspe.toml".to_string()
                }
                None => format!("available tasks: {}", available.join(", ")),
            }),
            RuntimeError::MissingRequired(missing) => Some(format!(
                "set them with `jaspe env set {}=<value>` or export them in your shell",
                missing.first().map_or("KEY", String::as_str)
            )),
            RuntimeError::UnknownProfile { available, .. } => Some(if available.is_empty() {
                "create a profile with `jaspe env set KEY=VALUE --profile <name>`".to_string()
            } else {
                format!("available profiles: {}", available.join(", "))
            }),
            RuntimeError::Spawn { .. } => Some(
                "check that the program is installed and on your PATH (try `jaspe doctor`)"
                    .to_string(),
            ),
            RuntimeError::TaskFailed { .. } => None,
            _ => None,
        }
    }
}
