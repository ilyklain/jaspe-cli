use anyhow::Result;
use jaspe_core::{CoreError, jaspe_version};
use jaspe_template::fetch::Fetcher;
use jaspe_template::registry::TemplateOrigin;
use jaspe_template::{Source, TemplateEntry, TemplateKind, validate_template_dir};
use jaspe_utils::error::UsageError;
use serde_json::json;

use crate::app::App;
use crate::cli::TemplateCommand;

pub fn run(app: &App, command: TemplateCommand) -> Result<()> {
    match command {
        TemplateCommand::List { kind } => list(app, kind),
        TemplateCommand::Install { source, force } => install(app, &source, force),
        TemplateCommand::Update { name } => update(app, name),
        TemplateCommand::Info { name } => info(app, &name),
        TemplateCommand::Remove { name } => remove(app, &name),
        TemplateCommand::Validate { path } => validate(app, &path),
    }
}

fn origin_label(entry: &TemplateEntry) -> String {
    match &entry.origin {
        TemplateOrigin::BuiltIn => "built-in".to_string(),
        TemplateOrigin::Installed(meta) => meta.source.canonical(),
    }
}

fn parse_kind(value: &str) -> Result<TemplateKind> {
    match value {
        "project" => Ok(TemplateKind::Project),
        "plugin" => Ok(TemplateKind::Plugin),
        other => Err(UsageError::new(format!("unknown template kind `{other}`"))
            .with_hint("use `project` or `plugin`")
            .into()),
    }
}

fn list(app: &App, kind: Option<String>) -> Result<()> {
    let ui = &app.ui;
    let filter = kind.as_deref().map(parse_kind).transpose()?;
    let entries: Vec<TemplateEntry> = app
        .ctx
        .template_registry()
        .list()
        .map_err(CoreError::from)?
        .into_iter()
        .filter(|e| filter.as_ref().is_none_or(|k| e.kind() == k))
        .collect();
    if ui.is_json() {
        return ui.json(
            &entries
                .iter()
                .map(|e| {
                    json!({
                        "name": e.name(),
                        "kind": e.kind().label(),
                        "version": e.manifest.template.version,
                        "description": e.manifest.template.description,
                        "origin": origin_label(e),
                    })
                })
                .collect::<Vec<_>>(),
        );
    }
    ui.header("Templates");
    if entries.is_empty() {
        ui.note("No templates available.");
        return Ok(());
    }
    let rows: Vec<Vec<String>> = entries
        .iter()
        .map(|e| {
            vec![
                e.name().to_string(),
                e.kind().label().to_string(),
                e.manifest.template.version.clone(),
                e.manifest.template.description.clone(),
                ui.dim(origin_label(e)),
            ]
        })
        .collect();
    ui.table(&["Name", "Kind", "Version", "Description", "Origin"], &rows);
    ui.blank();
    ui.hint("create a project with `jaspe create <name> --template <name>`");
    Ok(())
}

fn install(app: &App, source: &str, force: bool) -> Result<()> {
    let ui = &app.ui;
    let parsed = Source::parse(source, app.cwd()).map_err(CoreError::from)?;
    let downloader = app.ctx.downloader()?;
    let fetcher = Fetcher::new(&downloader);
    let spinner = ui.spinner(format!("Installing {}", parsed.canonical()));
    let entry = app
        .ctx
        .template_registry()
        .install(&parsed, &fetcher, force, &jaspe_version().to_string())
        .map_err(CoreError::from)?;
    spinner.clear();
    if ui.is_json() {
        return ui.json(&json!({"name": entry.name(), "version": entry.manifest.template.version, "path": entry.path}));
    }
    ui.ok(format!(
        "Installed {} {}",
        ui.bold(entry.name()),
        ui.dim(format!(
            "v{} ({})",
            entry.manifest.template.version,
            entry.kind().label()
        ))
    ));
    ui.hint(match entry.kind() {
        TemplateKind::Plugin => format!(
            "create a plugin with `jaspe create plugin <name> --template {}`",
            entry.name()
        ),
        TemplateKind::Project => format!(
            "create a project with `jaspe create <name> --template {}`",
            entry.name()
        ),
    });
    Ok(())
}

fn update(app: &App, name: Option<String>) -> Result<()> {
    let ui = &app.ui;
    let registry = app.ctx.template_registry();
    let names: Vec<String> = match name {
        Some(name) => vec![name],
        None => registry
            .installed()
            .map_err(CoreError::from)?
            .iter()
            .map(|e| e.name().to_string())
            .collect(),
    };
    if names.is_empty() {
        ui.note("No installed templates to update.");
        return Ok(());
    }
    let downloader = app.ctx.downloader()?;
    let fetcher = Fetcher::new(&downloader);
    let mut results = Vec::new();
    for name in &names {
        let spinner = ui.spinner(format!("Updating {name}"));
        let outcome = registry
            .update(name, &fetcher, &jaspe_version().to_string())
            .map_err(CoreError::from)?;
        spinner.clear();
        if outcome.changed {
            ui.ok(format!(
                "{name}: {} → {}",
                outcome.from_version, outcome.to_version
            ));
        } else {
            ui.ok(format!(
                "{name}: already up to date ({})",
                outcome.to_version
            ));
        }
        results.push(json!({"name": name, "changed": outcome.changed, "from": outcome.from_version, "to": outcome.to_version}));
    }
    if ui.is_json() {
        return ui.json(&results);
    }
    Ok(())
}

fn info(app: &App, name: &str) -> Result<()> {
    let ui = &app.ui;
    let registry = app.ctx.template_registry();
    let entry = registry.find(name, None).map_err(CoreError::from)?;
    if ui.is_json() {
        return ui.json(&json!({
            "name": entry.name(),
            "kind": entry.kind().label(),
            "origin": origin_label(&entry),
            "path": entry.path,
            "manifest": entry.manifest,
        }));
    }
    ui.header("Template");
    let template = &entry.manifest.template;
    let mut rows = vec![
        ("Name", ui.bold(entry.name())),
        ("Version", template.version.clone()),
        ("Kind", entry.kind().label().to_string()),
        ("Description", template.description.clone()),
        ("Origin", origin_label(&entry)),
    ];
    if let TemplateOrigin::Installed(meta) = &entry.origin {
        rows.push((
            "Installed",
            jaspe_utils::time::format_utc(meta.installed_at),
        ));
        if let Some(revision) = &meta.revision {
            rows.push(("Revision", revision.clone()));
        }
    }
    ui.kv(&rows);
    if !entry.manifest.variables.is_empty() {
        ui.blank();
        ui.section("Variables");
        let table: Vec<Vec<String>> = entry
            .manifest
            .variables
            .iter()
            .map(|v| {
                vec![
                    v.name.clone(),
                    v.prompt.clone().unwrap_or_default(),
                    v.default.clone().unwrap_or_default(),
                    if v.required {
                        "yes".to_string()
                    } else {
                        String::new()
                    },
                ]
            })
            .collect();
        ui.table(&["Name", "Prompt", "Default", "Required"], &table);
    }
    if !entry.manifest.hooks.post_create.is_empty() {
        ui.blank();
        ui.section("Post-create commands (asked before running)");
        ui.bullets(&entry.manifest.hooks.post_create);
    }
    Ok(())
}

fn remove(app: &App, name: &str) -> Result<()> {
    let ui = &app.ui;
    let entry = app
        .ctx
        .template_registry()
        .remove(name)
        .map_err(CoreError::from)?;
    if ui.is_json() {
        return ui.json(&json!({"removed": entry.name()}));
    }
    ui.ok(format!("Removed template {}", entry.name()));
    Ok(())
}

fn validate(app: &App, path: &std::path::Path) -> Result<()> {
    let ui = &app.ui;
    let dir = app.absolute(path);
    let report = validate_template_dir(&dir);
    if ui.is_json() {
        return ui.json(&json!({"valid": report.is_valid(), "errors": report.errors, "warnings": report.warnings}));
    }
    ui.header("Template Validation");
    for warning in &report.warnings {
        ui.warn(warning);
    }
    for error in &report.errors {
        ui.error(error);
    }
    if report.is_valid() {
        ui.ok(format!("{} is a valid template", dir.display()));
        Ok(())
    } else {
        Err(crate::app::SilentExit(1).into())
    }
}
