use std::path::PathBuf;

use jaspe_utils::archive::ArchiveError;
use jaspe_utils::fs::FsError;
use jaspe_utils::{Diagnostic, ErrorCategory};

#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    #[error("plugin `{name}` is not installed")]
    NotInstalled {
        name: String,
        suggestion: Option<String>,
    },
    #[error("plugin `{0}` is already installed")]
    AlreadyInstalled(String),
    #[error("plugin `{0}` is disabled")]
    Disabled(String),
    #[error("invalid plugin at `{}`: {message}", path.display())]
    Invalid { path: PathBuf, message: String },
    #[error("invalid plugin source `{source_text}`: {message}")]
    BadSource {
        source_text: String,
        message: String,
    },
    #[error("plugin `{name}` requires Jaspe CLI {required}, but this is {current}")]
    Incompatible {
        name: String,
        required: String,
        current: String,
    },
    #[error("plugin `{name}` speaks protocol {plugin}, but this Jaspe CLI speaks protocol {host}")]
    ProtocolMismatch {
        name: String,
        plugin: u32,
        host: u32,
    },
    #[error(
        "integrity check failed for plugin `{name}`: the installed module no longer matches its recorded checksum"
    )]
    Integrity { name: String },
    #[error("plugin needs permissions that have not been granted: {}", .0.join("; "))]
    NeedsApproval(Vec<String>),
    #[error("plugin `{plugin}` has no command `{command}`")]
    UnknownCommand {
        plugin: String,
        command: String,
        suggestion: Option<String>,
    },
    #[error("configuration for plugin `{plugin}` is invalid: {}", problems.join("; "))]
    BadConfig {
        plugin: String,
        problems: Vec<String>,
    },
    #[error("the WebAssembly runtime failed: {0}")]
    Runtime(String),
    #[error("plugin `{plugin}` crashed: {message}")]
    Trapped {
        plugin: String,
        message: String,
        logs: String,
    },
    #[error("plugin `{plugin}` was stopped after {seconds}s without finishing")]
    Timeout { plugin: String, seconds: u64 },
    #[error("plugin `{plugin}` returned an unreadable result: {message}")]
    BadResponse { plugin: String, message: String },
    #[error("plugin `{plugin}` failed: {message}")]
    Failed {
        plugin: String,
        code: String,
        message: String,
        hint: Option<String>,
    },
    #[error("no plugin provides the command `{command}`")]
    CommandNotFound {
        command: String,
        suggestion: Option<String>,
    },
    #[error("command `{command}` is provided by several plugins: {}", plugins.join(", "))]
    AmbiguousCommand {
        command: String,
        plugins: Vec<String>,
    },
    #[error(transparent)]
    Archive(#[from] ArchiveError),
    #[error(transparent)]
    Cache(#[from] jaspe_cache::CacheError),
    #[error(transparent)]
    Config(#[from] jaspe_config::ConfigError),
    #[error(transparent)]
    Fs(#[from] FsError),
}

pub type PluginResult<T> = Result<T, PluginError>;

impl Diagnostic for PluginError {
    fn category(&self) -> ErrorCategory {
        match self {
            PluginError::NotInstalled { .. }
            | PluginError::CommandNotFound { .. }
            | PluginError::UnknownCommand { .. } => ErrorCategory::NotFound,
            PluginError::AlreadyInstalled(_) | PluginError::AmbiguousCommand { .. } => {
                ErrorCategory::Conflict
            }
            PluginError::BadSource { .. } => ErrorCategory::Usage,
            PluginError::Invalid { .. } | PluginError::BadConfig { .. } => ErrorCategory::Config,
            PluginError::Cache(inner) => inner.category(),
            PluginError::Config(inner) => inner.category(),
            PluginError::Fs(inner) => inner.category(),
            PluginError::Archive(inner) => inner.category(),
            _ => ErrorCategory::Plugin,
        }
    }

    fn hint(&self) -> Option<String> {
        match self {
            PluginError::NotInstalled { suggestion, .. } => Some(match suggestion {
                Some(name) => {
                    format!("did you mean `{name}`? List plugins with `jaspe plugin list`")
                }
                None => "list installed plugins with `jaspe plugin list`".to_string(),
            }),
            PluginError::AlreadyInstalled(name) => Some(format!(
                "use `jaspe plugin update {name}` or reinstall with --force"
            )),
            PluginError::Disabled(name) => {
                Some(format!("enable it with `jaspe plugin enable {name}`"))
            }
            PluginError::Incompatible { .. } => {
                Some("upgrade Jaspe CLI with `jaspe update`".to_string())
            }
            PluginError::Integrity { name } => Some(format!(
                "reinstall it with `jaspe plugin install --force <source>` ({name})"
            )),
            PluginError::NeedsApproval(_) => {
                Some("review and approve the permissions, or pass --yes".to_string())
            }
            PluginError::UnknownCommand {
                plugin, suggestion, ..
            } => Some(match suggestion {
                Some(name) => format!("did you mean `{name}`? See `jaspe plugin info {plugin}`"),
                None => format!("see the available commands with `jaspe plugin info {plugin}`"),
            }),
            PluginError::BadConfig { plugin, .. } => Some(format!(
                "fix the `[plugins.{plugin}]` table in jaspe.toml; see `jaspe plugin info {plugin}`"
            )),
            PluginError::Timeout { .. } => Some(
                "raise `[limits] timeout_secs` in the plugin manifest or investigate the plugin"
                    .to_string(),
            ),
            PluginError::Failed { hint, .. } => hint.clone(),
            PluginError::CommandNotFound { suggestion, .. } => suggestion
                .as_ref()
                .map(|name| format!("did you mean `{name}`?"))
                .or_else(|| Some("list plugin commands with `jaspe plugin list`".to_string())),
            PluginError::AmbiguousCommand { command, plugins } => plugins
                .first()
                .map(|plugin| format!("run it explicitly: `jaspe plugin run {plugin} {command}`")),
            _ => None,
        }
    }
}
