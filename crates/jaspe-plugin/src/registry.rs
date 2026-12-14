use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use jaspe_cache::Downloader;
use jaspe_utils::fs::{ensure_dir, io_error, remove_dir_if_exists, unique_suffix, write_atomic};
use jaspe_utils::hash::sha256_file;
use jaspe_utils::text::suggest;
use jaspe_utils::time::now_unix;
use semver::Version;
use serde::{Deserialize, Serialize};

use crate::error::{PluginError, PluginResult};
use crate::host::{Invocation, PluginHost, RunOutcome};
use crate::manifest::{INSTALLED_WASM, PluginManifest};
use crate::options::{resolve_config, table_to_json};
use crate::permissions::{Capabilities, ConfigAccess};
use crate::protocol::{ProjectContext, Request};
use crate::source::PluginSource;
use crate::stage::{Prepared, prepare};

const REGISTRY_SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub version: String,
    pub source: String,
    pub enabled: bool,
    pub installed_at: u64,
    pub updated_at: u64,
    pub sha256: String,
    #[serde(default)]
    pub granted: Capabilities,
}

#[derive(Debug, Serialize, Deserialize)]
struct RegistryFile {
    schema_version: u32,
    #[serde(default)]
    plugins: BTreeMap<String, Record>,
}

impl Default for RegistryFile {
    fn default() -> Self {
        Self {
            schema_version: REGISTRY_SCHEMA,
            plugins: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PluginEntry {
    pub name: String,
    pub record: Record,
    pub dir: PathBuf,
    pub manifest: Option<PluginManifest>,
    pub problem: Option<String>,
}

impl PluginEntry {
    pub fn effective(&self) -> Capabilities {
        match &self.manifest {
            Some(manifest) => manifest.capabilities.effective(&self.record.granted),
            None => Capabilities::default(),
        }
    }

    pub fn pending_permissions(&self) -> Vec<String> {
        match &self.manifest {
            Some(manifest) => manifest.capabilities.missing_from(&self.record.granted),
            None => Vec::new(),
        }
    }

    pub fn wasm_path(&self) -> PathBuf {
        self.dir.join(INSTALLED_WASM)
    }

    pub fn is_healthy(&self) -> bool {
        self.problem.is_none() && self.manifest.is_some()
    }
}

#[derive(Debug, Clone)]
pub struct InstallOptions {
    pub granted: Capabilities,
    pub force: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub struct InstallReport {
    pub name: String,
    pub version: String,
    pub previous: Option<String>,
    pub pending_permissions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateOutcome {
    Unchanged {
        version: String,
    },
    Updated {
        from: String,
        to: String,
        newly_granted: Vec<String>,
    },
}

#[derive(Debug, Clone)]
pub struct ProjectInput {
    pub root: PathBuf,
    pub name: Option<String>,
    pub plugin_config: toml::Table,
    pub full_config: Option<toml::Table>,
}

#[derive(Debug, Clone)]
pub struct RunContext {
    pub host_version: Version,
    pub project: Option<ProjectInput>,
    pub interactive: bool,
    pub color: bool,
}

#[derive(Debug, Clone)]
pub struct CommandRef {
    pub plugin: String,
    pub command: String,
    pub description: String,
}

#[derive(Debug, Clone)]
pub struct PluginRegistry {
    dir: PathBuf,
    file: PathBuf,
}

impl PluginRegistry {
    pub fn new(plugins_dir: impl Into<PathBuf>, registry_file: impl Into<PathBuf>) -> Self {
        Self {
            dir: plugins_dir.into(),
            file: registry_file.into(),
        }
    }

    pub fn plugins_dir(&self) -> &Path {
        &self.dir
    }

    fn load(&self) -> PluginResult<RegistryFile> {
        let Some(text) = jaspe_utils::fs::read_optional(&self.file)? else {
            return Ok(RegistryFile::default());
        };
        let file: RegistryFile = toml::from_str(&text).map_err(|err| PluginError::Invalid {
            path: self.file.clone(),
            message: err.to_string().trim().to_string(),
        })?;
        if file.schema_version > REGISTRY_SCHEMA {
            return Err(PluginError::Invalid {
                path: self.file.clone(),
                message: format!(
                    "registry schema {} is newer than this Jaspe CLI understands ({REGISTRY_SCHEMA})",
                    file.schema_version
                ),
            });
        }
        Ok(file)
    }

    fn save(&self, file: &RegistryFile) -> PluginResult<()> {
        let text = toml::to_string_pretty(file).map_err(|err| PluginError::Invalid {
            path: self.file.clone(),
            message: err.to_string(),
        })?;
        if let Some(parent) = self.file.parent() {
            ensure_dir(parent)?;
        }
        write_atomic(&self.file, text.as_bytes())?;
        Ok(())
    }

    fn entry_from(&self, name: &str, record: Record) -> PluginEntry {
        let dir = self.dir.join(name);
        let (manifest, problem) = match PluginManifest::load(&dir) {
            Ok(manifest) if manifest.name() == name => (Some(manifest), None),
            Ok(manifest) => (
                None,
                Some(format!(
                    "the manifest declares `{}` instead of `{name}`",
                    manifest.name()
                )),
            ),
            Err(err) => (None, Some(err.to_string())),
        };
        PluginEntry {
            name: name.to_string(),
            record,
            dir,
            manifest,
            problem,
        }
    }

    pub fn list(&self) -> PluginResult<Vec<PluginEntry>> {
        let file = self.load()?;
        Ok(file
            .plugins
            .into_iter()
            .map(|(name, record)| self.entry_from(&name, record))
            .collect())
    }

    pub fn get(&self, name: &str) -> PluginResult<PluginEntry> {
        let mut file = self.load()?;
        match file.plugins.remove(name) {
            Some(record) => Ok(self.entry_from(name, record)),
            None => {
                let suggestion = suggest(name, file.plugins.keys().map(String::as_str));
                Err(PluginError::NotInstalled {
                    name: name.to_string(),
                    suggestion,
                })
            }
        }
    }

    pub fn prepare(
        &self,
        source: &PluginSource,
        downloader: Option<&Downloader>,
        refresh: bool,
    ) -> PluginResult<Prepared> {
        prepare(&self.dir, source, downloader, refresh)
    }

    fn place(&self, prepared: &Prepared) -> PluginResult<()> {
        let target = self.dir.join(prepared.manifest.name());
        if !target.exists() {
            fs::rename(&prepared.staged, &target).map_err(io_error("install", &target))?;
            return Ok(());
        }
        let backup = self.dir.join(format!(".old-{}", unique_suffix()));
        fs::rename(&target, &backup).map_err(io_error("replace", &target))?;
        if let Err(err) = fs::rename(&prepared.staged, &target) {
            let _ = fs::rename(&backup, &target);
            return Err(io_error("install", &target)(err).into());
        }
        let _ = remove_dir_if_exists(&backup);
        Ok(())
    }

    pub fn install(
        &self,
        prepared: &Prepared,
        options: InstallOptions,
    ) -> PluginResult<InstallReport> {
        let name = prepared.manifest.name().to_string();
        let mut file = self.load()?;
        let previous = file.plugins.get(&name).cloned();
        if previous.is_some() && !options.force {
            return Err(PluginError::AlreadyInstalled(name));
        }
        let granted = options.granted.clone();
        self.place(prepared)?;
        let now = now_unix();
        let record = Record {
            version: prepared.manifest.plugin.version.clone(),
            source: prepared.source.clone(),
            enabled: options.enabled,
            installed_at: previous.as_ref().map(|r| r.installed_at).unwrap_or(now),
            updated_at: now,
            sha256: prepared.sha256.clone(),
            granted,
        };
        let pending = prepared.manifest.capabilities.missing_from(&record.granted);
        let version = record.version.clone();
        file.plugins.insert(name.clone(), record);
        self.save(&file)?;
        Ok(InstallReport {
            name,
            version,
            previous: previous.map(|r| r.version),
            pending_permissions: pending,
        })
    }

    pub fn update(
        &self,
        name: &str,
        downloader: Option<&Downloader>,
        cwd: &Path,
        approve: &dyn Fn(&[String]) -> bool,
    ) -> PluginResult<UpdateOutcome> {
        let entry = self.get(name)?;
        let source = PluginSource::parse(&entry.record.source, cwd)?;
        let prepared = self.prepare(&source, downloader, true)?;
        if prepared.manifest.name() != name {
            return Err(PluginError::Invalid {
                path: PathBuf::from(&entry.record.source),
                message: format!(
                    "the source now provides `{}` instead of `{name}`",
                    prepared.manifest.name()
                ),
            });
        }
        if prepared.sha256 == entry.record.sha256
            && prepared.manifest.plugin.version == entry.record.version
        {
            return Ok(UpdateOutcome::Unchanged {
                version: entry.record.version,
            });
        }
        let missing = prepared
            .manifest
            .capabilities
            .missing_from(&entry.record.granted);
        let mut granted = entry.record.granted.clone();
        if !missing.is_empty() {
            if !approve(&missing) {
                return Err(PluginError::NeedsApproval(missing));
            }
            granted = granted.union(&prepared.manifest.capabilities);
        }
        let from = entry.record.version.clone();
        let to = prepared.manifest.plugin.version.clone();
        self.place(&prepared)?;
        let mut file = self.load()?;
        file.plugins.insert(
            name.to_string(),
            Record {
                version: to.clone(),
                source: entry.record.source,
                enabled: entry.record.enabled,
                installed_at: entry.record.installed_at,
                updated_at: now_unix(),
                sha256: prepared.sha256.clone(),
                granted,
            },
        );
        self.save(&file)?;
        Ok(UpdateOutcome::Updated {
            from,
            to,
            newly_granted: missing,
        })
    }

    pub fn remove(&self, name: &str) -> PluginResult<PluginEntry> {
        let entry = self.get(name)?;
        let mut file = self.load()?;
        file.plugins.remove(name);
        self.save(&file)?;
        remove_dir_if_exists(&entry.dir)?;
        Ok(entry)
    }

    pub fn set_enabled(&self, name: &str, enabled: bool) -> PluginResult<PluginEntry> {
        let mut file = self.load()?;
        let Some(record) = file.plugins.get_mut(name) else {
            return Err(self.get(name).err().unwrap_or(PluginError::NotInstalled {
                name: name.to_string(),
                suggestion: None,
            }));
        };
        record.enabled = enabled;
        self.save(&file)?;
        self.get(name)
    }

    pub fn grant_requested(&self, name: &str) -> PluginResult<PluginEntry> {
        let entry = self.get(name)?;
        let Some(manifest) = &entry.manifest else {
            return Err(PluginError::Invalid {
                path: entry.dir.clone(),
                message: entry.problem.clone().unwrap_or_default(),
            });
        };
        let mut file = self.load()?;
        if let Some(record) = file.plugins.get_mut(name) {
            record.granted = record.granted.union(&manifest.capabilities);
        }
        self.save(&file)?;
        self.get(name)
    }

    pub fn revoke_all(&self, name: &str) -> PluginResult<PluginEntry> {
        self.get(name)?;
        let mut file = self.load()?;
        if let Some(record) = file.plugins.get_mut(name) {
            record.granted = Capabilities::default();
        }
        self.save(&file)?;
        self.get(name)
    }

    pub fn commands(&self) -> PluginResult<Vec<CommandRef>> {
        let mut commands = Vec::new();
        for entry in self.list()? {
            if !entry.record.enabled {
                continue;
            }
            if let Some(manifest) = &entry.manifest {
                for command in &manifest.commands {
                    commands.push(CommandRef {
                        plugin: entry.name.clone(),
                        command: command.name.clone(),
                        description: command.description.clone(),
                    });
                }
            }
        }
        Ok(commands)
    }

    pub fn find_command(&self, command: &str) -> PluginResult<CommandRef> {
        let commands = self.commands()?;
        let matches: Vec<&CommandRef> = commands.iter().filter(|c| c.command == command).collect();
        match matches.as_slice() {
            [single] => Ok((*single).clone()),
            [] => Err(PluginError::CommandNotFound {
                command: command.to_string(),
                suggestion: suggest(command, commands.iter().map(|c| c.command.as_str())),
            }),
            many => Err(PluginError::AmbiguousCommand {
                command: command.to_string(),
                plugins: many.iter().map(|c| c.plugin.clone()).collect(),
            }),
        }
    }

    pub fn invocation(
        &self,
        name: &str,
        command: &str,
        args: Vec<String>,
        context: &RunContext,
    ) -> PluginResult<Invocation> {
        let entry = self.get(name)?;
        if !entry.record.enabled {
            return Err(PluginError::Disabled(name.to_string()));
        }
        let Some(manifest) = entry.manifest.clone() else {
            return Err(PluginError::Invalid {
                path: entry.dir.clone(),
                message: entry
                    .problem
                    .clone()
                    .unwrap_or_else(|| "the plugin is damaged".to_string()),
            });
        };
        manifest.check_compatibility(&context.host_version)?;
        if manifest.command(command).is_none() {
            return Err(PluginError::UnknownCommand {
                plugin: name.to_string(),
                command: command.to_string(),
                suggestion: manifest.suggest_command(command),
            });
        }
        let wasm = entry.wasm_path();
        let actual = sha256_file(&wasm).map_err(|_| PluginError::Integrity {
            name: name.to_string(),
        })?;
        if actual != entry.record.sha256 {
            return Err(PluginError::Integrity {
                name: name.to_string(),
            });
        }

        let effective = manifest.capabilities.effective(&entry.record.granted);
        let supplied = match (&context.project, effective.project_config) {
            (Some(project), access) if access >= ConfigAccess::Plugin => {
                project.plugin_config.clone()
            }
            _ => toml::Table::new(),
        };
        let config = resolve_config(&manifest, &supplied)?;

        let mut request = Request::new(name, command, args);
        request.config = config;
        request.interactive = context.interactive;
        request.color = context.color;
        request.jaspe_version = context.host_version.to_string();
        for key in &effective.env {
            if let Ok(value) = std::env::var(key) {
                request.env.insert(key.clone(), value);
            }
        }
        let mut project_root = None;
        if let Some(project) = &context.project {
            let full = match (&project.full_config, effective.project_config) {
                (Some(table), ConfigAccess::Full) => Some(table_to_json(table)),
                _ => None,
            };
            request.project = Some(ProjectContext {
                name: project.name.clone(),
                root: "/project".to_string(),
                config: full,
            });
            project_root = Some(project.root.clone());
        }

        Ok(Invocation {
            manifest,
            wasm,
            effective,
            project_root,
            request,
        })
    }

    pub fn run(
        &self,
        host: &PluginHost,
        name: &str,
        command: &str,
        args: Vec<String>,
        context: &RunContext,
    ) -> PluginResult<RunOutcome> {
        let invocation = self.invocation(name, command, args, context)?;
        host.run(&invocation)?.check()
    }
}
