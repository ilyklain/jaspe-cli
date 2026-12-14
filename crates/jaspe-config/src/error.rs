use std::path::PathBuf;

use jaspe_utils::fs::FsError;
use jaspe_utils::{Diagnostic, ErrorCategory};

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("no `{file}` found in `{}` or any parent directory", start.display())]
    ProjectNotFound { file: &'static str, start: PathBuf },
    #[error("failed to parse `{}`: {message}", path.display())]
    Parse { path: PathBuf, message: String },
    #[error("invalid configuration in `{}`: {message}", path.display())]
    Invalid { path: PathBuf, message: String },
    #[error("`{}` uses schema version {found}, but this Jaspe CLI only understands up to version {supported}", path.display())]
    TooNew {
        path: PathBuf,
        found: u32,
        supported: u32,
    },
    #[error("`{}` already exists", .0.display())]
    AlreadyExists(PathBuf),
    #[error("cannot determine the Jaspe home directory; set the JASPE_HOME environment variable")]
    NoHome,
    #[error("failed to serialize configuration: {0}")]
    Serialize(String),
    #[error("unknown configuration key `{0}`")]
    UnknownKey(String),
    #[error("invalid value for `{key}`: {message}")]
    InvalidValue { key: String, message: String },
    #[error(transparent)]
    Fs(#[from] FsError),
}

pub type ConfigResult<T> = Result<T, ConfigError>;

impl Diagnostic for ConfigError {
    fn category(&self) -> ErrorCategory {
        match self {
            ConfigError::ProjectNotFound { .. } => ErrorCategory::NotFound,
            ConfigError::AlreadyExists(_) => ErrorCategory::Conflict,
            ConfigError::UnknownKey(_) | ConfigError::InvalidValue { .. } => ErrorCategory::Usage,
            ConfigError::Fs(inner) => inner.category(),
            _ => ErrorCategory::Config,
        }
    }

    fn hint(&self) -> Option<String> {
        match self {
            ConfigError::ProjectNotFound { .. } => {
                Some("run `jaspe init` to create a jaspe.toml in this directory".to_string())
            }
            ConfigError::TooNew { .. } => Some("upgrade Jaspe CLI with `jaspe update`".to_string()),
            ConfigError::NoHome => Some("set JASPE_HOME to a writable directory".to_string()),
            ConfigError::AlreadyExists(_) => Some("pass --force to overwrite it".to_string()),
            ConfigError::Parse { .. } | ConfigError::Invalid { .. } => Some(
                "fix the file by hand; docs/configuration.md lists every key and its type"
                    .to_string(),
            ),
            _ => None,
        }
    }
}
