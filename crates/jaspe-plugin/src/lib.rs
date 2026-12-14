pub mod error;
pub mod host;
pub mod manifest;
pub mod options;
pub mod permissions;
pub mod protocol;
pub mod registry;
pub mod source;
pub mod stage;

pub use error::{PluginError, PluginResult};
pub use host::{Invocation, LogEntry, PluginHost, RunOutcome};
pub use manifest::{PROTOCOL_VERSION, PluginManifest};
pub use permissions::{Capabilities, ConfigAccess};
pub use registry::{
    CommandRef, InstallOptions, InstallReport, PluginEntry, PluginRegistry, ProjectInput, Record,
    RunContext, UpdateOutcome,
};
pub use source::PluginSource;
pub use stage::{PackReport, Prepared, pack_plugin};
