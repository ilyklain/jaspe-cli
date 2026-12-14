use std::path::PathBuf;

use jaspe_utils::fs::FsError;
use jaspe_utils::{Diagnostic, ErrorCategory};

#[derive(Debug, thiserror::Error)]
pub enum WorkspaceError {
    #[error("workspace `{0}` does not exist")]
    UnknownWorkspace(String),
    #[error("workspace `{0}` already exists")]
    WorkspaceExists(String),
    #[error("no workspace is active")]
    NoActiveWorkspace,
    #[error("project `{name}` was not found in workspace `{workspace}`")]
    UnknownProject {
        name: String,
        workspace: String,
        suggestion: Option<String>,
    },
    #[error("project `{0}` is already registered")]
    DuplicateName(String),
    #[error("`{}` is already registered as `{name}`", path.display())]
    DuplicatePath { name: String, path: PathBuf },
    #[error("`{}` is not a directory", .0.display())]
    NotADirectory(PathBuf),
    #[error("project `{name}` is missing: `{}` no longer exists", path.display())]
    Missing { name: String, path: PathBuf },
    #[error("invalid name: {0}")]
    InvalidName(String),
    #[error("workspace file `{}` is invalid: {message}", path.display())]
    Corrupt { path: PathBuf, message: String },
    #[error(transparent)]
    Fs(#[from] FsError),
}

pub type WorkspaceResult<T> = Result<T, WorkspaceError>;

impl Diagnostic for WorkspaceError {
    fn category(&self) -> ErrorCategory {
        match self {
            WorkspaceError::UnknownWorkspace(_)
            | WorkspaceError::NoActiveWorkspace
            | WorkspaceError::UnknownProject { .. }
            | WorkspaceError::Missing { .. } => ErrorCategory::NotFound,
            WorkspaceError::WorkspaceExists(_)
            | WorkspaceError::DuplicateName(_)
            | WorkspaceError::DuplicatePath { .. } => ErrorCategory::Conflict,
            WorkspaceError::NotADirectory(_) | WorkspaceError::InvalidName(_) => {
                ErrorCategory::Usage
            }
            WorkspaceError::Corrupt { .. } => ErrorCategory::Config,
            WorkspaceError::Fs(inner) => inner.category(),
        }
    }

    fn hint(&self) -> Option<String> {
        match self {
            WorkspaceError::NoActiveWorkspace => {
                Some("create one with `jaspe workspace init <name>`".to_string())
            }
            WorkspaceError::UnknownWorkspace(_) => {
                Some("list workspaces with `jaspe workspace list --all`".to_string())
            }
            WorkspaceError::UnknownProject { suggestion, .. } => Some(match suggestion {
                Some(name) => format!("did you mean `{name}`?"),
                None => "list projects with `jaspe workspace list`".to_string(),
            }),
            WorkspaceError::DuplicateName(_) => Some("choose another name with --name".to_string()),
            WorkspaceError::Missing { name, .. } => Some(format!(
                "point it at the new location with `jaspe workspace relocate {name} <path>` or drop it with `jaspe workspace remove {name}`"
            )),
            _ => None,
        }
    }
}
