pub mod builtin;
pub mod error;
pub mod fetch;
pub mod manifest;
pub mod registry;
pub mod render;
pub mod scaffold;
pub mod source;
pub mod validate;
pub mod vars;

pub use error::{TemplateError, TemplateResult};
pub use manifest::{MANIFEST_FILE, TemplateKind, TemplateManifest, Variable, VariableKind};
pub use registry::{InstalledMeta, Registry, TemplateEntry, TemplateOrigin, UpdateOutcome};
pub use scaffold::{GenerateOptions, GenerateReport, generate};
pub use source::Source;
pub use validate::{ValidationReport, validate_template_dir};
pub use vars::{Prompter, ResolveOptions, resolve_variables};
