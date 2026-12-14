use std::path::PathBuf;

use jaspe_utils::fs::FsError;
use jaspe_utils::{Diagnostic, ErrorCategory};

#[derive(Debug, thiserror::Error)]
pub enum TemplateError {
    #[error("template `{name}` was not found")]
    NotFound {
        name: String,
        suggestion: Option<String>,
    },
    #[error("template `{0}` is already installed")]
    AlreadyInstalled(String),
    #[error("template `{0}` is built in and cannot be removed or updated")]
    BuiltIn(String),
    #[error("invalid template at `{}`: {message}", path.display())]
    Invalid { path: PathBuf, message: String },
    #[error("invalid template source `{source_text}`: {message}")]
    BadSource {
        source_text: String,
        message: String,
    },
    #[error("`{}` is not empty", .0.display())]
    TargetNotEmpty(PathBuf),
    #[error("refusing to overwrite existing files: {}", .0.join(", "))]
    WouldOverwrite(Vec<String>),
    #[error("{0}")]
    Render(String),
    #[error("variable `{name}`: {message}")]
    Variable { name: String, message: String },
    #[error("git failed for `{url}`: {message}")]
    Git { url: String, message: String },
    #[error(transparent)]
    Archive(#[from] jaspe_utils::archive::ArchiveError),
    #[error("cancelled")]
    Cancelled,
    #[error("template requires Jaspe CLI {required}, but this is {current}")]
    Incompatible { required: String, current: String },
    #[error(transparent)]
    Cache(#[from] jaspe_cache::CacheError),
    #[error(transparent)]
    Config(#[from] jaspe_config::ConfigError),
    #[error(transparent)]
    Fs(#[from] FsError),
}

pub type TemplateResult<T> = Result<T, TemplateError>;

impl Diagnostic for TemplateError {
    fn category(&self) -> ErrorCategory {
        match self {
            TemplateError::NotFound { .. } => ErrorCategory::NotFound,
            TemplateError::AlreadyInstalled(_)
            | TemplateError::TargetNotEmpty(_)
            | TemplateError::WouldOverwrite(_) => ErrorCategory::Conflict,
            TemplateError::BuiltIn(_)
            | TemplateError::BadSource { .. }
            | TemplateError::Variable { .. } => ErrorCategory::Usage,
            TemplateError::Invalid { .. }
            | TemplateError::Render(_)
            | TemplateError::Incompatible { .. } => ErrorCategory::Config,
            TemplateError::Git { .. } => ErrorCategory::Process,
            TemplateError::Cancelled => ErrorCategory::Cancelled,
            TemplateError::Cache(inner) => inner.category(),
            TemplateError::Config(inner) => inner.category(),
            TemplateError::Fs(inner) => inner.category(),
            _ => ErrorCategory::General,
        }
    }

    fn hint(&self) -> Option<String> {
        match self {
            TemplateError::NotFound { suggestion, .. } => Some(match suggestion {
                Some(name) => {
                    format!("did you mean `{name}`? List templates with `jaspe template list`")
                }
                None => "list available templates with `jaspe template list`".to_string(),
            }),
            TemplateError::AlreadyInstalled(name) => Some(format!(
                "use `jaspe template update {name}` or reinstall with --force"
            )),
            TemplateError::TargetNotEmpty(_) => {
                Some("choose a new directory name or pass --force to merge into it".to_string())
            }
            TemplateError::Git { .. } => {
                Some("make sure git is installed and the repository is reachable".to_string())
            }
            TemplateError::Invalid { .. } => {
                Some("check the template with `jaspe template validate <path>`".to_string())
            }
            TemplateError::Incompatible { .. } => {
                Some("upgrade Jaspe CLI with `jaspe update`".to_string())
            }
            _ => None,
        }
    }
}
