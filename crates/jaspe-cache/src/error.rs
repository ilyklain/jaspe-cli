use jaspe_utils::fs::FsError;
use jaspe_utils::{Diagnostic, ErrorCategory};

#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    #[error("download of `{url}` failed: {message}")]
    Download { url: String, message: String },
    #[error("`{url}` answered with HTTP {status}")]
    Status { url: String, status: u16 },
    #[error("download of `{url}` exceeds the {limit} byte limit")]
    TooLarge { url: String, limit: u64 },
    #[error("checksum mismatch for `{url}`: expected {expected}, got {actual}")]
    Checksum {
        url: String,
        expected: String,
        actual: String,
    },
    #[error("only http and https URLs can be downloaded, got `{0}`")]
    UnsupportedScheme(String),
    #[error("`{0}` is not cached and offline mode is enabled")]
    Offline(String),
    #[error("cache metadata at `{path}` is invalid: {message}")]
    Metadata { path: String, message: String },
    #[error(transparent)]
    Fs(#[from] FsError),
}

pub type CacheResult<T> = Result<T, CacheError>;

impl Diagnostic for CacheError {
    fn category(&self) -> ErrorCategory {
        match self {
            CacheError::Download { .. }
            | CacheError::Status { .. }
            | CacheError::TooLarge { .. }
            | CacheError::Offline(_) => ErrorCategory::Network,
            CacheError::UnsupportedScheme(_) => ErrorCategory::Usage,
            CacheError::Fs(inner) => inner.category(),
            _ => ErrorCategory::General,
        }
    }

    fn hint(&self) -> Option<String> {
        match self {
            CacheError::Offline(_) => {
                Some("disable offline mode with `jaspe config set cache.offline false`".to_string())
            }
            CacheError::Download { .. } => {
                Some("check your network connection or proxy settings and try again".to_string())
            }
            CacheError::Metadata { .. } => {
                Some("run `jaspe cache prune` to drop damaged entries".to_string())
            }
            _ => None,
        }
    }
}
