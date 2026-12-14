use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jaspe_utils::fs::{normalize_relative, read_to_string};
use jaspe_utils::text::suggest;
use jaspe_utils::validate::validate_identifier;
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};

use crate::error::{PluginError, PluginResult};
use crate::permissions::Capabilities;

pub const MANIFEST_FILE: &str = "plugin.toml";
pub const PROTOCOL_VERSION: u32 = 1;
pub const INSTALLED_WASM: &str = "plugin.wasm";

pub const DEFAULT_TIMEOUT_SECS: u64 = 30;
pub const DEFAULT_MEMORY_MB: u64 = 128;
pub const DEFAULT_OUTPUT_KB: u64 = 1024;
pub const MAX_TIMEOUT_SECS: u64 = 600;
pub const MAX_MEMORY_MB: u64 = 1024;
pub const MAX_OUTPUT_KB: u64 = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginManifest {
    pub plugin: PluginMeta,
    #[serde(default)]
    pub compatibility: Compatibility,
    pub entry: Entry,
    #[serde(default)]
    pub commands: Vec<CommandSpec>,
    #[serde(default)]
    pub capabilities: Capabilities,
    #[serde(default)]
    pub options: Vec<OptionSpec>,
    #[serde(default)]
    pub limits: Limits,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginMeta {
    pub name: String,
    pub version: String,
    pub description: String,
    #[serde(default)]
    pub authors: Vec<String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub homepage: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Compatibility {
    pub jaspe: String,
    pub protocol: u32,
}

impl Default for Compatibility {
    fn default() -> Self {
        Self {
            jaspe: "*".to_string(),
            protocol: PROTOCOL_VERSION,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    Wasm,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub kind: EntryKind,
    pub file: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandSpec {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub usage: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OptionKind {
    String,
    Bool,
    Integer,
    Choice,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionSpec {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: OptionKind,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub default: Option<toml::Value>,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub choices: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    pub timeout_secs: u64,
    pub memory_mb: u64,
    pub max_output_kb: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            memory_mb: DEFAULT_MEMORY_MB,
            max_output_kb: DEFAULT_OUTPUT_KB,
        }
    }
}

impl Limits {
    pub fn timeout(&self) -> Duration {
        Duration::from_secs(self.timeout_secs)
    }

    pub fn memory_bytes(&self) -> usize {
        (self.memory_mb as usize).saturating_mul(1024 * 1024)
    }

    pub fn max_output_bytes(&self) -> usize {
        (self.max_output_kb as usize).saturating_mul(1024)
    }
}

fn invalid(path: &Path, message: impl Into<String>) -> PluginError {
    PluginError::Invalid {
        path: path.to_path_buf(),
        message: message.into(),
    }
}

impl PluginManifest {
    pub fn parse(text: &str, origin: &Path) -> PluginResult<PluginManifest> {
        let mut manifest: PluginManifest = toml::from_str(text)
            .map_err(|err| invalid(origin, err.to_string().trim().to_string()))?;
        manifest.validate(origin)?;
        Ok(manifest)
    }

    pub fn load(dir: &Path) -> PluginResult<PluginManifest> {
        let file = dir.join(MANIFEST_FILE);
        if !file.is_file() {
            return Err(invalid(dir, format!("`{MANIFEST_FILE}` is missing")));
        }
        let text = read_to_string(&file)?;
        Self::parse(&text, &file)
    }

    pub fn name(&self) -> &str {
        &self.plugin.name
    }

    pub fn version(&self) -> Version {
        Version::parse(&self.plugin.version).unwrap_or_else(|_| Version::new(0, 0, 0))
    }

    pub fn command(&self, name: &str) -> Option<&CommandSpec> {
        self.commands.iter().find(|c| c.name == name)
    }

    pub fn suggest_command(&self, name: &str) -> Option<String> {
        let names: Vec<&str> = self.commands.iter().map(|c| c.name.as_str()).collect();
        suggest(name, names)
    }

    pub fn entry_path(&self, dir: &Path) -> PluginResult<PathBuf> {
        let relative = normalize_relative(&self.entry.file).map_err(|_| {
            invalid(
                dir,
                format!(
                    "entry file `{}` must stay inside the plugin",
                    self.entry.file
                ),
            )
        })?;
        Ok(dir.join(relative))
    }

    pub fn check_compatibility(&self, host_version: &Version) -> PluginResult<()> {
        let requirement =
            VersionReq::parse(&self.compatibility.jaspe).map_err(|err| PluginError::Invalid {
                path: PathBuf::from(MANIFEST_FILE),
                message: format!(
                    "compatibility.jaspe `{}` is not a version requirement: {err}",
                    self.compatibility.jaspe
                ),
            })?;
        let release = Version::new(host_version.major, host_version.minor, host_version.patch);
        if !requirement.matches(&release) {
            return Err(PluginError::Incompatible {
                name: self.plugin.name.clone(),
                required: self.compatibility.jaspe.clone(),
                current: host_version.to_string(),
            });
        }
        if self.compatibility.protocol != PROTOCOL_VERSION {
            return Err(PluginError::ProtocolMismatch {
                name: self.plugin.name.clone(),
                plugin: self.compatibility.protocol,
                host: PROTOCOL_VERSION,
            });
        }
        Ok(())
    }

    fn validate(&mut self, origin: &Path) -> PluginResult<()> {
        validate_identifier("plugin", &self.plugin.name).map_err(|m| invalid(origin, m))?;
        Version::parse(&self.plugin.version).map_err(|err| {
            invalid(
                origin,
                format!(
                    "version `{}` is not valid semver: {err}",
                    self.plugin.version
                ),
            )
        })?;
        if self.plugin.description.trim().is_empty() {
            return Err(invalid(origin, "plugin.description cannot be empty"));
        }
        VersionReq::parse(&self.compatibility.jaspe).map_err(|err| {
            invalid(
                origin,
                format!(
                    "compatibility.jaspe `{}` is not a version requirement: {err}",
                    self.compatibility.jaspe
                ),
            )
        })?;
        let entry = normalize_relative(&self.entry.file).map_err(|_| {
            invalid(
                origin,
                format!(
                    "entry.file `{}` must be a relative path without `..`",
                    self.entry.file
                ),
            )
        })?;
        if entry.as_os_str().is_empty()
            || entry.extension().and_then(|e| e.to_str()) != Some("wasm")
        {
            return Err(invalid(origin, "entry.file must point to a `.wasm` file"));
        }
        if self.commands.is_empty() {
            return Err(invalid(
                origin,
                "a plugin must declare at least one [[commands]] entry",
            ));
        }
        let mut seen = BTreeSet::new();
        for command in &self.commands {
            validate_identifier("command", &command.name).map_err(|m| invalid(origin, m))?;
            if !seen.insert(command.name.clone()) {
                return Err(invalid(
                    origin,
                    format!("command `{}` is declared twice", command.name),
                ));
            }
            if command.description.trim().is_empty() {
                return Err(invalid(
                    origin,
                    format!("command `{}` needs a description", command.name),
                ));
            }
        }
        self.capabilities
            .normalize()
            .map_err(|m| invalid(origin, m))?;
        let mut option_names = BTreeSet::new();
        for option in &self.options {
            validate_identifier("option", &option.name).map_err(|m| invalid(origin, m))?;
            if !option_names.insert(option.name.clone()) {
                return Err(invalid(
                    origin,
                    format!("option `{}` is declared twice", option.name),
                ));
            }
            if option.kind == OptionKind::Choice && option.choices.is_empty() {
                return Err(invalid(
                    origin,
                    format!("option `{}` is a choice but lists no choices", option.name),
                ));
            }
            if let Some(default) = &option.default {
                crate::options::check_value(option, default).map_err(|m| {
                    invalid(origin, format!("default for option `{}`: {m}", option.name))
                })?;
            }
        }
        let limits = &self.limits;
        if limits.timeout_secs == 0 || limits.timeout_secs > MAX_TIMEOUT_SECS {
            return Err(invalid(
                origin,
                format!("limits.timeout_secs must be between 1 and {MAX_TIMEOUT_SECS}"),
            ));
        }
        if limits.memory_mb == 0 || limits.memory_mb > MAX_MEMORY_MB {
            return Err(invalid(
                origin,
                format!("limits.memory_mb must be between 1 and {MAX_MEMORY_MB}"),
            ));
        }
        if limits.max_output_kb == 0 || limits.max_output_kb > MAX_OUTPUT_KB {
            return Err(invalid(
                origin,
                format!("limits.max_output_kb must be between 1 and {MAX_OUTPUT_KB}"),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const SAMPLE: &str = r#"
[plugin]
name = "hello"
version = "1.2.3"
description = "Says hello"
authors = ["Ada"]

[compatibility]
jaspe = ">=0.1.0"
protocol = 1

[entry]
kind = "wasm"
file = "target/wasm32-wasip1/release/hello.wasm"

[[commands]]
name = "greet"
description = "Greets"

[capabilities]
filesystem_read = ["src"]
network = ["api.github.com"]
project_config = "plugin"

[[options]]
name = "greeting"
type = "string"
default = "Hello"
"#;

    fn parse(text: &str) -> PluginResult<PluginManifest> {
        PluginManifest::parse(text, Path::new("plugin.toml"))
    }

    #[test]
    fn parses_a_full_manifest() {
        let manifest = parse(SAMPLE).unwrap();
        assert_eq!(manifest.name(), "hello");
        assert_eq!(manifest.version(), Version::new(1, 2, 3));
        assert_eq!(manifest.commands.len(), 1);
        assert_eq!(manifest.limits, Limits::default());
        assert!(manifest.command("greet").is_some());
    }

    #[test]
    fn rejects_unknown_fields() {
        let text = format!("{SAMPLE}\n[mystery]\nvalue = 1\n");
        assert!(parse(&text).is_err());
    }

    #[test]
    fn rejects_bad_names_versions_and_entries() {
        assert!(parse(&SAMPLE.replace("name = \"hello\"", "name = \"Bad Name\"")).is_err());
        assert!(parse(&SAMPLE.replace("1.2.3", "one")).is_err());
        assert!(
            parse(&SAMPLE.replace("target/wasm32-wasip1/release/hello.wasm", "../hello.wasm"))
                .is_err()
        );
        assert!(parse(&SAMPLE.replace("hello.wasm", "hello.exe")).is_err());
        assert!(
            parse(&SAMPLE.replace(
                "filesystem_read = [\"src\"]",
                "filesystem_read = [\"../x\"]"
            ))
            .is_err()
        );
    }

    #[test]
    fn requires_commands_and_unique_names() {
        let without = SAMPLE.replace(
            "[[commands]]\nname = \"greet\"\ndescription = \"Greets\"\n",
            "",
        );
        assert!(parse(&without).is_err());
        let duplicated =
            format!("{SAMPLE}\n[[commands]]\nname = \"greet\"\ndescription = \"Again\"\n");
        assert!(parse(&duplicated).is_err());
    }

    #[test]
    fn compatibility_is_checked() {
        let manifest = parse(SAMPLE).unwrap();
        assert!(manifest.check_compatibility(&Version::new(0, 1, 0)).is_ok());
        assert!(
            manifest
                .check_compatibility(&Version::parse("0.2.0-beta.1").unwrap())
                .is_ok()
        );
        let strict = parse(&SAMPLE.replace(">=0.1.0", ">=9.0.0")).unwrap();
        assert!(matches!(
            strict.check_compatibility(&Version::new(0, 1, 0)),
            Err(PluginError::Incompatible { .. })
        ));
        let other_protocol = parse(&SAMPLE.replace("protocol = 1", "protocol = 2")).unwrap();
        assert!(matches!(
            other_protocol.check_compatibility(&Version::new(0, 1, 0)),
            Err(PluginError::ProtocolMismatch { .. })
        ));
    }

    #[test]
    fn limits_are_bounded() {
        let text = format!("{SAMPLE}\n[limits]\ntimeout_secs = 0\n");
        assert!(parse(&text).is_err());
        let text = format!("{SAMPLE}\n[limits]\nmemory_mb = 99999\n");
        assert!(parse(&text).is_err());
    }

    #[test]
    fn command_suggestions() {
        let manifest = parse(SAMPLE).unwrap();
        assert_eq!(manifest.suggest_command("gret").as_deref(), Some("greet"));
    }
}
