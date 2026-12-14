use std::path::{Path, PathBuf};

use jaspe_config::ProjectHandle;
use jaspe_config::project::{PROJECT_FILE, ProjectConfig, TaskConfig};
use jaspe_inspector::{InspectOptions, ProjectReport, inspect};
use jaspe_utils::fs::{canonicalize, read_optional};

use crate::defaults::clean_defaults;
use crate::error::{CoreError, CoreResult};

#[derive(Debug, Clone)]
pub struct InitRequest {
    pub dir: PathBuf,
    pub name: Option<String>,
    pub force: bool,
    pub dry_run: bool,
}

#[derive(Debug, Clone)]
pub struct InitReport {
    pub file: PathBuf,
    pub config: ProjectConfig,
    pub detected: String,
    pub tasks: Vec<String>,
    pub written: bool,
    pub toml: String,
}

fn required_from_example(dir: &Path) -> Vec<String> {
    let Ok(Some(text)) = read_optional(&dir.join(".env.example")) else {
        return Vec::new();
    };
    let mut keys = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim();
            if jaspe_utils::validate::validate_env_key(key).is_ok() && value.trim().is_empty() {
                keys.push(key.to_string());
            }
        }
    }
    keys
}

pub fn config_from_report(report: &ProjectReport, name: &str) -> ProjectConfig {
    let mut config = ProjectConfig::named(name);
    let commands = &report.commands;
    let entries = [
        ("install", &commands.install, "Install dependencies"),
        ("dev", &commands.dev, "Start the development server"),
        ("build", &commands.build, "Create a production build"),
        ("test", &commands.test, "Run the test suite"),
        ("lint", &commands.lint, "Check code style"),
    ];
    for (task, command, description) in entries {
        if let Some(command) = command {
            let mut config_task = TaskConfig::new(command.clone());
            config_task.description = Some(description.to_string());
            config.tasks.insert(task.to_string(), config_task);
        }
    }
    if config.tasks.contains_key("dev") {
        config.dev.task = Some("dev".to_string());
    }
    if config.tasks.contains_key("build") {
        config.build.task = Some("build".to_string());
    }
    let defaults = clean_defaults(report);
    config.clean.paths = defaults.paths;
    config.clean.deps = defaults.deps;
    if let Some(output) = defaults_output(report) {
        config.build.output = Some(output);
    }
    config
}

fn defaults_output(report: &ProjectReport) -> Option<String> {
    use jaspe_inspector::{Ecosystem, Framework};
    match report.primary_framework() {
        Some(Framework::Next) => Some(".next".to_string()),
        Some(Framework::Nuxt) => Some(".output".to_string()),
        Some(Framework::SvelteKit) => Some(".svelte-kit".to_string()),
        Some(Framework::Vue | Framework::React | Framework::Svelte | Framework::Angular) => {
            Some("dist".to_string())
        }
        _ => match report.primary_ecosystem() {
            Some(Ecosystem::Rust) => Some("target/release".to_string()),
            _ => None,
        },
    }
}

pub fn init(request: &InitRequest) -> CoreResult<InitReport> {
    if !request.dir.is_dir() {
        return Err(CoreError::Invalid(format!(
            "`{}` is not a directory",
            request.dir.display()
        )));
    }
    let dir = canonicalize(&request.dir)?;
    let file = dir.join(PROJECT_FILE);
    if file.exists() && !request.force {
        return Err(CoreError::Refused {
            action: format!("initialise `{}`", dir.display()),
            reason: format!("{PROJECT_FILE} already exists (use --force to replace it)"),
        });
    }
    let report = inspect(&dir, &InspectOptions::default())?;
    let name = request.name.clone().unwrap_or_else(|| report.name.clone());
    jaspe_utils::validate::validate_project_name(&name).map_err(CoreError::Invalid)?;
    let mut config = config_from_report(&report, &name);
    if dir.join(".env").is_file() {
        config.env.file = Some(".env".to_string());
    }
    config.env.required = required_from_example(&dir);
    let toml = config.to_toml()?;
    if !request.dry_run {
        let handle = ProjectHandle {
            root: dir.clone(),
            file: file.clone(),
            config: config.clone(),
            migration: jaspe_config::migrate::MigrationReport {
                from: config.schema_version,
                to: config.schema_version,
                steps: Vec::new(),
            },
        };
        handle.save()?;
    }
    Ok(InitReport {
        file,
        tasks: config.tasks.keys().cloned().collect(),
        detected: report.kind_label(),
        config,
        written: !request.dry_run,
        toml,
    })
}
