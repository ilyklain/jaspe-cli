use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use jaspe_utils::fs::{canonicalize, read_to_string, write_atomic};
use jaspe_utils::validate::{validate_env_key, validate_task_name};
use serde::{Deserialize, Serialize};

use crate::error::{ConfigError, ConfigResult};
use crate::migrate::{self, MigrationReport};

pub const PROJECT_FILE: &str = "jaspe.toml";
pub const PROJECT_SCHEMA_VERSION: u32 = 1;
pub const STATE_DIR: &str = ".jaspe";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectConfig {
    pub schema_version: u32,
    pub project: ProjectSection,
    pub dev: LifecycleSection,
    pub build: LifecycleSection,
    pub tasks: BTreeMap<String, TaskConfig>,
    pub env: EnvSection,
    pub clean: CleanSection,
    pub deploy: DeploySection,
    pub plugins: BTreeMap<String, toml::Table>,
}

impl Default for ProjectConfig {
    fn default() -> Self {
        Self {
            schema_version: PROJECT_SCHEMA_VERSION,
            project: ProjectSection::default(),
            dev: LifecycleSection::default(),
            build: LifecycleSection::default(),
            tasks: BTreeMap::new(),
            env: EnvSection::default(),
            clean: CleanSection::default(),
            deploy: DeploySection::default(),
            plugins: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectSection {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LifecycleSection {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

impl LifecycleSection {
    pub fn is_empty(&self) -> bool {
        self.task.is_none() && self.command.is_none() && self.output.is_none()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "TaskRepr")]
pub struct TaskConfig {
    pub command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub depends: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shell: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum TaskRepr {
    Short(String),
    Full(TaskFull),
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct TaskFull {
    command: String,
    description: Option<String>,
    cwd: Option<String>,
    env: BTreeMap<String, String>,
    depends: Vec<String>,
    profile: Option<String>,
    shell: Option<Vec<String>>,
    timeout: Option<String>,
}

impl From<TaskRepr> for TaskConfig {
    fn from(repr: TaskRepr) -> Self {
        match repr {
            TaskRepr::Short(command) => TaskConfig {
                command,
                ..TaskConfig::default()
            },
            TaskRepr::Full(full) => TaskConfig {
                command: full.command,
                description: full.description,
                cwd: full.cwd,
                env: full.env,
                depends: full.depends,
                profile: full.profile,
                shell: full.shell,
                timeout: full.timeout,
            },
        }
    }
}

impl TaskConfig {
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EnvSection {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub required: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub profiles: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CleanSection {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub deps: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub preserve: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DeploySection {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    pub build_first: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub targets: BTreeMap<String, DeployTarget>,
}

impl Default for DeploySection {
    fn default() -> Self {
        Self {
            default: None,
            build_first: true,
            targets: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DeployTarget {
    pub provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    pub keep_backups: u32,
}

impl Default for DeployTarget {
    fn default() -> Self {
        Self {
            provider: String::new(),
            description: None,
            source: None,
            destination: None,
            command: None,
            cwd: None,
            env: BTreeMap::new(),
            keep_backups: 3,
        }
    }
}

impl ProjectConfig {
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            project: ProjectSection {
                name: name.into(),
                ..ProjectSection::default()
            },
            ..Self::default()
        }
    }

    pub fn parse(text: &str, path: &Path) -> ConfigResult<(Self, MigrationReport)> {
        let mut table: toml::Table =
            text.parse()
                .map_err(|err: toml::de::Error| ConfigError::Parse {
                    path: path.to_path_buf(),
                    message: err.message().to_string(),
                })?;
        let report = migrate::run(
            &mut table,
            PROJECT_SCHEMA_VERSION,
            &migrate::project_migrations(),
            path,
        )?;
        let config: ProjectConfig =
            table
                .try_into()
                .map_err(|err: toml::de::Error| ConfigError::Parse {
                    path: path.to_path_buf(),
                    message: err.message().to_string(),
                })?;
        config.validate(path)?;
        Ok((config, report))
    }

    pub fn to_toml(&self) -> ConfigResult<String> {
        let mut config = self.clone();
        config.schema_version = PROJECT_SCHEMA_VERSION;
        toml::to_string_pretty(&config).map_err(|err| ConfigError::Serialize(err.to_string()))
    }

    pub fn validate(&self, path: &Path) -> ConfigResult<()> {
        let problems = self.problems();
        if problems.is_empty() {
            Ok(())
        } else {
            Err(ConfigError::Invalid {
                path: path.to_path_buf(),
                message: problems.join("; "),
            })
        }
    }

    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        for (name, task) in &self.tasks {
            if let Err(message) = validate_task_name(name) {
                problems.push(message);
            }
            if task.command.trim().is_empty() {
                problems.push(format!("task `{name}` has an empty command"));
            }
            for dependency in &task.depends {
                if !self.tasks.contains_key(dependency) {
                    problems.push(format!(
                        "task `{name}` depends on unknown task `{dependency}`"
                    ));
                }
            }
            for key in task.env.keys() {
                if let Err(message) = validate_env_key(key) {
                    problems.push(format!("task `{name}`: {message}"));
                }
            }
            if let Some(profile) = &task.profile
                && !self.env.profiles.contains_key(profile)
            {
                problems.push(format!(
                    "task `{name}` uses unknown environment profile `{profile}`"
                ));
            }
            if let Some(timeout) = &task.timeout
                && let Err(message) = jaspe_utils::units::parse_duration(timeout)
            {
                problems.push(format!("task `{name}`: {message}"));
            }
            if task.shell.as_ref().is_some_and(Vec::is_empty) {
                problems.push(format!("task `{name}` has an empty shell override"));
            }
        }
        if let Some(cycle) = self.find_cycle() {
            problems.push(format!(
                "tasks form a dependency cycle: {}",
                cycle.join(" -> ")
            ));
        }
        for (profile, vars) in &self.env.profiles {
            for key in vars.keys() {
                if let Err(message) = validate_env_key(key) {
                    problems.push(format!("env profile `{profile}`: {message}"));
                }
            }
        }
        for key in &self.env.required {
            if let Err(message) = validate_env_key(key) {
                problems.push(format!("env.required: {message}"));
            }
        }
        for (label, section) in [("dev", &self.dev), ("build", &self.build)] {
            if let Some(task) = &section.task
                && !self.tasks.contains_key(task)
            {
                problems.push(format!("[{label}] refers to unknown task `{task}`"));
            }
        }
        if let Some(default) = &self.deploy.default
            && !self.deploy.targets.contains_key(default)
        {
            problems.push(format!(
                "deploy.default refers to unknown target `{default}`"
            ));
        }
        for (name, target) in &self.deploy.targets {
            if target.provider.trim().is_empty() {
                problems.push(format!("deploy target `{name}` has no provider"));
            }
        }
        problems
    }

    pub fn find_cycle(&self) -> Option<Vec<String>> {
        #[derive(Clone, Copy, PartialEq)]
        enum Mark {
            Visiting,
            Done,
        }
        fn visit(
            name: &str,
            config: &ProjectConfig,
            marks: &mut BTreeMap<String, Mark>,
            stack: &mut Vec<String>,
        ) -> Option<Vec<String>> {
            match marks.get(name) {
                Some(Mark::Done) => return None,
                Some(Mark::Visiting) => {
                    let start = stack.iter().position(|n| n == name).unwrap_or(0);
                    let mut cycle: Vec<String> = stack[start..].to_vec();
                    cycle.push(name.to_string());
                    return Some(cycle);
                }
                None => {}
            }
            marks.insert(name.to_string(), Mark::Visiting);
            stack.push(name.to_string());
            if let Some(task) = config.tasks.get(name) {
                for dependency in &task.depends {
                    if config.tasks.contains_key(dependency)
                        && let Some(cycle) = visit(dependency, config, marks, stack)
                    {
                        return Some(cycle);
                    }
                }
            }
            stack.pop();
            marks.insert(name.to_string(), Mark::Done);
            None
        }
        let mut marks = BTreeMap::new();
        let mut stack = Vec::new();
        self.tasks
            .keys()
            .find_map(|name| visit(name, self, &mut marks, &mut stack))
    }

    pub fn env_for_profile(&self, profile: &str) -> BTreeMap<String, String> {
        self.env.profiles.get(profile).cloned().unwrap_or_default()
    }

    pub fn profile_names(&self) -> BTreeSet<String> {
        self.env.profiles.keys().cloned().collect()
    }

    pub fn plugin_settings(&self, plugin: &str) -> toml::Table {
        self.plugins.get(plugin).cloned().unwrap_or_default()
    }
}

#[derive(Debug, Clone)]
pub struct ProjectHandle {
    pub root: PathBuf,
    pub file: PathBuf,
    pub config: ProjectConfig,
    pub migration: MigrationReport,
}

impl ProjectHandle {
    pub fn find_root(start: &Path) -> Option<PathBuf> {
        let start = canonicalize(start).unwrap_or_else(|_| start.to_path_buf());
        start
            .ancestors()
            .find(|dir| dir.join(PROJECT_FILE).is_file())
            .map(Path::to_path_buf)
    }

    pub fn discover(start: &Path) -> ConfigResult<Self> {
        let root = Self::find_root(start).ok_or_else(|| ConfigError::ProjectNotFound {
            file: PROJECT_FILE,
            start: start.to_path_buf(),
        })?;
        Self::load(&root)
    }

    pub fn load(root: &Path) -> ConfigResult<Self> {
        let file = root.join(PROJECT_FILE);
        let text = read_to_string(&file)?;
        let (config, migration) = ProjectConfig::parse(&text, &file)?;
        Ok(Self {
            root: root.to_path_buf(),
            file,
            config,
            migration,
        })
    }

    pub fn save(&self) -> ConfigResult<()> {
        write_atomic(&self.file, self.config.to_toml()?.as_bytes())?;
        Ok(())
    }

    pub fn state_dir(&self) -> PathBuf {
        self.root.join(STATE_DIR)
    }

    pub fn resolve(&self, relative: &str) -> ConfigResult<PathBuf> {
        Ok(jaspe_utils::fs::safe_join(&self.root, relative)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> ConfigResult<ProjectConfig> {
        ProjectConfig::parse(text, Path::new("jaspe.toml")).map(|(config, _)| config)
    }

    #[test]
    fn parses_spec_example() {
        let config = parse(
            r#"
schema_version = 1
[project]
name = "my-project"

[tasks.dev]
command = "npm run dev"

[tasks.build]
command = "npm run build"

[tasks.test]
command = "npm run test"

[tasks.lint]
command = "npm run lint"
"#,
        )
        .unwrap();
        assert_eq!(config.project.name, "my-project");
        assert_eq!(config.tasks.len(), 4);
        assert_eq!(config.tasks["lint"].command, "npm run lint");
    }

    #[test]
    fn short_task_form() {
        let config = parse("schema_version = 1\n[tasks]\ntest = \"cargo test\"\n").unwrap();
        assert_eq!(config.tasks["test"].command, "cargo test");
    }

    #[test]
    fn unknown_fields_are_rejected() {
        assert!(parse("schema_version = 1\n[project]\nnmae = \"x\"\n").is_err());
        assert!(parse("schema_version = 1\n[tasks.a]\ncommand = \"x\"\nbogus = 1\n").is_err());
    }

    #[test]
    fn detects_dependency_problems() {
        let missing = parse("schema_version = 1\n[tasks.a]\ncommand = \"x\"\ndepends = [\"b\"]\n");
        assert!(
            missing
                .unwrap_err()
                .to_string()
                .contains("unknown task `b`")
        );

        let cycle = parse(
            "schema_version = 1\n[tasks.a]\ncommand = \"x\"\ndepends = [\"b\"]\n[tasks.b]\ncommand = \"y\"\ndepends = [\"a\"]\n",
        );
        assert!(cycle.unwrap_err().to_string().contains("cycle"));
    }

    #[test]
    fn rejects_empty_commands_and_bad_env() {
        assert!(parse("schema_version = 1\n[tasks.a]\ncommand = \"  \"\n").is_err());
        assert!(parse("schema_version = 1\n[env.profiles.default]\n\"1BAD\" = \"x\"\n").is_err());
    }

    #[test]
    fn round_trips() {
        let mut config = ProjectConfig::named("demo");
        config.tasks.insert("build".into(), TaskConfig::new("make"));
        config
            .env
            .profiles
            .entry("default".into())
            .or_default()
            .insert("A".into(), "1".into());
        let text = config.to_toml().unwrap();
        let reparsed = parse(&text).unwrap();
        assert_eq!(reparsed, config);
    }

    #[test]
    fn legacy_files_are_migrated_on_parse() {
        let (config, report) = ProjectConfig::parse(
            "[project]\nname = \"old\"\n[scripts]\nbuild = \"make\"\n",
            Path::new("jaspe.toml"),
        )
        .unwrap();
        assert!(report.changed());
        assert_eq!(config.tasks["build"].command, "make");
    }

    #[test]
    fn discovery_walks_up() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("a").join("b");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(
            dir.path().join(PROJECT_FILE),
            "schema_version = 1\n[project]\nname = \"found\"\n",
        )
        .unwrap();
        let handle = ProjectHandle::discover(&nested).unwrap();
        assert_eq!(handle.config.project.name, "found");
        let outside = tempfile::tempdir().unwrap();
        assert!(matches!(
            ProjectHandle::discover(outside.path()),
            Err(ConfigError::ProjectNotFound { .. })
        ));
    }
}
