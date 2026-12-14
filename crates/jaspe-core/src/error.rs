use std::path::PathBuf;

use jaspe_utils::archive::ArchiveError;
use jaspe_utils::error::{Cancelled, UsageError};
use jaspe_utils::fs::FsError;
use jaspe_utils::{Diagnostic, ErrorCategory};

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("{0}")]
    Invalid(String),
    #[error("there is nothing to {action} in this project")]
    NothingToRun { action: &'static str, hint: String },
    #[error("git is not installed or not on PATH")]
    GitMissing,
    #[error("`{}` is not inside a git repository", .0.display())]
    NotARepository(PathBuf),
    #[error("git {command} failed: {message}")]
    Git { command: String, message: String },
    #[error("unknown deploy target `{name}`")]
    UnknownTarget {
        name: String,
        suggestion: Option<String>,
        available: Vec<String>,
    },
    #[error("no deploy targets are configured")]
    NoTargets,
    #[error("deploy target `{target}`: {message}")]
    Deploy { target: String, message: String },
    #[error("update failed: {0}")]
    Update(String),
    #[error("refusing to {action}: {reason}")]
    Refused { action: String, reason: String },
    #[error(transparent)]
    Template(#[from] jaspe_template::TemplateError),
    #[error(transparent)]
    Plugin(#[from] jaspe_plugin::PluginError),
    #[error(transparent)]
    Config(#[from] jaspe_config::ConfigError),
    #[error(transparent)]
    Runtime(#[from] jaspe_runtime::RuntimeError),
    #[error(transparent)]
    Workspace(#[from] jaspe_workspace::WorkspaceError),
    #[error(transparent)]
    Cache(#[from] jaspe_cache::CacheError),
    #[error(transparent)]
    Inspect(#[from] jaspe_inspector::InspectError),
    #[error(transparent)]
    Archive(#[from] ArchiveError),
    #[error(transparent)]
    Fs(#[from] FsError),
}

pub type CoreResult<T> = Result<T, CoreError>;

impl Diagnostic for CoreError {
    fn category(&self) -> ErrorCategory {
        match self {
            CoreError::Invalid(_) => ErrorCategory::Usage,
            CoreError::NothingToRun { .. } => ErrorCategory::NotFound,
            CoreError::GitMissing | CoreError::NotARepository(_) => ErrorCategory::NotFound,
            CoreError::Git { .. } => ErrorCategory::Process,
            CoreError::UnknownTarget { .. } | CoreError::NoTargets => ErrorCategory::NotFound,
            CoreError::Deploy { .. } => ErrorCategory::Process,
            CoreError::Update(_) => ErrorCategory::Network,
            CoreError::Refused { .. } => ErrorCategory::Conflict,
            CoreError::Template(inner) => inner.category(),
            CoreError::Plugin(inner) => inner.category(),
            CoreError::Config(inner) => inner.category(),
            CoreError::Runtime(inner) => inner.category(),
            CoreError::Workspace(inner) => inner.category(),
            CoreError::Cache(inner) => inner.category(),
            CoreError::Inspect(inner) => inner.category(),
            CoreError::Archive(inner) => inner.category(),
            CoreError::Fs(inner) => inner.category(),
        }
    }

    fn hint(&self) -> Option<String> {
        match self {
            CoreError::NothingToRun { hint, .. } => Some(hint.clone()),
            CoreError::GitMissing => {
                Some("install git from https://git-scm.com and try again".to_string())
            }
            CoreError::NotARepository(_) => {
                Some("create a repository with `jaspe git init`".to_string())
            }
            CoreError::UnknownTarget {
                suggestion,
                available,
                ..
            } => Some(match suggestion {
                Some(name) => format!("did you mean `{name}`?"),
                None => format!("available targets: {}", available.join(", ")),
            }),
            CoreError::NoTargets => {
                Some("add a `[deploy.targets.<name>]` table to jaspe.toml".to_string())
            }
            CoreError::Template(inner) => inner.hint(),
            CoreError::Plugin(inner) => inner.hint(),
            CoreError::Config(inner) => inner.hint(),
            CoreError::Runtime(inner) => inner.hint(),
            CoreError::Workspace(inner) => inner.hint(),
            CoreError::Cache(inner) => inner.hint(),
            _ => None,
        }
    }

    fn exit_code(&self) -> i32 {
        match self {
            CoreError::Template(inner) => inner.exit_code(),
            CoreError::Plugin(inner) => inner.exit_code(),
            CoreError::Config(inner) => inner.exit_code(),
            CoreError::Runtime(inner) => inner.exit_code(),
            CoreError::Workspace(inner) => inner.exit_code(),
            CoreError::Cache(inner) => inner.exit_code(),
            _ => self.category().exit_code(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Classified {
    pub category: ErrorCategory,
    pub hint: Option<String>,
    pub exit_code: i32,
}

macro_rules! match_types {
    ($cause:expr, $($ty:ty),+ $(,)?) => {
        $(
            if let Some(found) = $cause.downcast_ref::<$ty>() {
                return Some(Classified {
                    category: found.category(),
                    hint: found.hint(),
                    exit_code: found.exit_code(),
                });
            }
        )+
    };
}

fn classify_cause(cause: &(dyn std::error::Error + 'static)) -> Option<Classified> {
    match_types!(
        cause,
        CoreError,
        jaspe_template::TemplateError,
        jaspe_plugin::PluginError,
        jaspe_config::ConfigError,
        jaspe_runtime::RuntimeError,
        jaspe_workspace::WorkspaceError,
        jaspe_cache::CacheError,
        jaspe_inspector::InspectError,
        ArchiveError,
        FsError,
        UsageError,
        Cancelled,
    );
    None
}

pub fn classify(error: &anyhow::Error) -> Classified {
    error
        .chain()
        .find_map(classify_cause)
        .unwrap_or(Classified {
            category: ErrorCategory::General,
            hint: None,
            exit_code: ErrorCategory::General.exit_code(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_through_context_layers() {
        let error = anyhow::Error::new(jaspe_plugin::PluginError::Disabled("x".into()))
            .context("while running");
        let classified = classify(&error);
        assert_eq!(classified.category, ErrorCategory::Plugin);
        assert_eq!(classified.exit_code, 7);
        assert!(classified.hint.unwrap().contains("jaspe plugin enable"));
    }

    #[test]
    fn unknown_errors_are_general() {
        let classified = classify(&anyhow::anyhow!("boom"));
        assert_eq!(classified.exit_code, 1);
    }

    #[test]
    fn usage_and_cancel_have_their_codes() {
        assert_eq!(
            classify(&anyhow::Error::new(UsageError::new("bad"))).exit_code,
            2
        );
        assert_eq!(classify(&anyhow::Error::new(Cancelled)).exit_code, 130);
    }
}
