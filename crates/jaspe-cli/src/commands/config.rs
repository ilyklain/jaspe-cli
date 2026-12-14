use std::path::PathBuf;

use anyhow::Result;
use jaspe_config::edit::EditableDocument;
use jaspe_config::{ConfigError, GlobalConfig, ProjectConfig, ProjectHandle};
use jaspe_core::CoreError;
use jaspe_utils::error::UsageError;
use serde_json::json;

use crate::app::App;
use crate::cli::ConfigCommand;

enum Scope {
    Global(PathBuf),
    Project(PathBuf),
}

impl Scope {
    fn path(&self) -> &PathBuf {
        match self {
            Scope::Global(p) | Scope::Project(p) => p,
        }
    }

    fn validate(&self, text: &str) -> Result<(), ConfigError> {
        match self {
            Scope::Global(path) => GlobalConfig::parse(text, path).map(|_| ()),
            Scope::Project(path) => ProjectConfig::parse(text, path).map(|_| ()),
        }
    }
}

fn rejected(change: String, err: ConfigError) -> anyhow::Error {
    match err {
        ConfigError::Parse { message, .. } | ConfigError::Invalid { message, .. } => {
            UsageError::new(format!("{change}: {message}"))
                .with_hint(
                    "nothing was changed; docs/configuration.md lists every key and its type",
                )
                .into()
        }
        other => CoreError::from(other).into(),
    }
}

fn scope(app: &App, project: bool) -> Result<Scope> {
    if project {
        let handle = app.project()?;
        Ok(Scope::Project(handle.file))
    } else {
        Ok(Scope::Global(app.ctx.paths.global_config()))
    }
}

pub fn run(app: &App, command: ConfigCommand) -> Result<()> {
    let ui = &app.ui;
    match command {
        ConfigCommand::Path => {
            let project = ProjectHandle::find_root(app.cwd())
                .map(|root| root.join(jaspe_config::PROJECT_FILE));
            if ui.is_json() {
                return ui.json(&json!({"global": app.ctx.paths.global_config(), "project": project, "home": app.ctx.paths.root()}));
            }
            ui.kv(&[
                ("Home", app.ctx.paths.root().display().to_string()),
                (
                    "Global",
                    app.ctx.paths.global_config().display().to_string(),
                ),
                (
                    "Project",
                    project
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| ui.dim("not inside a project")),
                ),
            ]);
            Ok(())
        }
        ConfigCommand::Show { project } => {
            let scope = scope(app, project)?;
            let text = match &scope {
                Scope::Global(_) => app.ctx.global.to_toml().map_err(CoreError::from)?,
                Scope::Project(_) => app.project()?.config.to_toml().map_err(CoreError::from)?,
            };
            if ui.is_json() {
                let value: toml::Value =
                    toml::from_str(&text).map_err(|e| CoreError::Invalid(e.to_string()))?;
                return ui.json(&value);
            }
            ui.print(text.trim_end());
            Ok(())
        }
        ConfigCommand::Get { key, project } => {
            let scope = scope(app, project)?;
            let text = match &scope {
                Scope::Global(_) => app.ctx.global.to_toml().map_err(CoreError::from)?,
                Scope::Project(_) => app.project()?.config.to_toml().map_err(CoreError::from)?,
            };
            let table: toml::Table =
                toml::from_str(&text).map_err(|e| CoreError::Invalid(e.to_string()))?;
            match lookup(&table, &key) {
                Some(value) => {
                    ui.print(value);
                    Ok(())
                }
                None => Err(UsageError::new(format!("`{key}` is not set"))
                    .with_hint("run `jaspe config show` to see what is configured")
                    .into()),
            }
        }
        ConfigCommand::Set {
            key,
            value,
            project,
        } => {
            let scope = scope(app, project)?;
            let mut document = EditableDocument::open(scope.path()).map_err(CoreError::from)?;
            document.set(&key, &value).map_err(CoreError::from)?;
            scope
                .validate(&document.render())
                .map_err(|err| rejected(format!("cannot set `{key}` to `{value}`"), err))?;
            if let Some(parent) = scope.path().parent() {
                jaspe_utils::fs::ensure_dir(parent).map_err(CoreError::from)?;
            }
            document.save().map_err(CoreError::from)?;
            ui.ok(format!("{key} updated in {}", scope.path().display()));
            Ok(())
        }
        ConfigCommand::Unset { key, project } => {
            let scope = scope(app, project)?;
            let mut document = EditableDocument::open(scope.path()).map_err(CoreError::from)?;
            if !document.unset(&key) {
                ui.note(format!("{key} was not set"));
                return Ok(());
            }
            scope
                .validate(&document.render())
                .map_err(|err| rejected(format!("cannot remove `{key}`"), err))?;
            document.save().map_err(CoreError::from)?;
            ui.ok(format!("{key} removed from {}", scope.path().display()));
            Ok(())
        }
        ConfigCommand::Migrate { project } => {
            if project {
                let handle = app.project()?;
                if !handle.migration.changed() {
                    ui.ok(format!(
                        "{} already uses the current schema",
                        handle.file.display()
                    ));
                    return Ok(());
                }
                let steps = handle.migration.steps.clone();
                handle.save().map_err(CoreError::from)?;
                ui.ok(format!(
                    "Upgraded {} (schema {} → {})",
                    handle.file.display(),
                    handle.migration.from,
                    handle.migration.to
                ));
                ui.bullets(&steps);
                return Ok(());
            }
            let (config, report) =
                GlobalConfig::load_with_report(&app.ctx.paths).map_err(CoreError::from)?;
            if !report.changed() {
                ui.ok("The global configuration already uses the current schema");
                return Ok(());
            }
            config.save(&app.ctx.paths).map_err(CoreError::from)?;
            ui.ok(format!(
                "Upgraded the global configuration (schema {} → {})",
                report.from, report.to
            ));
            ui.bullets(&report.steps);
            Ok(())
        }
    }
}

fn lookup(table: &toml::Table, key: &str) -> Option<String> {
    let mut parts = key.split('.').filter(|p| !p.is_empty());
    let mut current = table.get(parts.next()?)?;
    for part in parts {
        current = current.get(part)?;
    }
    Some(match current {
        toml::Value::String(s) => s.clone(),
        other => other.to_string(),
    })
}
