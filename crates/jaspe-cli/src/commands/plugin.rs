use anyhow::Result;
use jaspe_core::plugins::run_context;
use jaspe_core::{CoreError, jaspe_version};
use jaspe_plugin::protocol::Block;
use jaspe_plugin::{
    Capabilities, InstallOptions, PluginEntry, PluginHost, PluginManifest, PluginSource,
    RunOutcome, UpdateOutcome, pack_plugin,
};
use jaspe_utils::time::format_elapsed;
use jaspe_utils::units::format_bytes;
use serde_json::json;

use crate::app::App;
use crate::cli::PluginCommand;

pub fn run(app: &App, command: PluginCommand) -> Result<()> {
    match command {
        PluginCommand::List => list(app),
        PluginCommand::Install { source, force, yes } => install(app, &source, force, yes),
        PluginCommand::Remove { name } => remove(app, &name),
        PluginCommand::Update { name, yes } => update(app, name, yes),
        PluginCommand::Info { name } => info(app, &name),
        PluginCommand::Enable { name } => toggle(app, &name, true),
        PluginCommand::Disable { name } => toggle(app, &name, false),
        PluginCommand::Run {
            plugin,
            command,
            args,
        } => invoke(app, &plugin, &command, args),
        PluginCommand::Grant { name } => grant(app, &name),
        PluginCommand::Revoke { name } => revoke(app, &name),
        PluginCommand::Pack { path, output } => pack(app, &path, output),
    }
}

fn status_label(app: &App, entry: &PluginEntry) -> String {
    let ui = &app.ui;
    if !entry.is_healthy() {
        ui.bad("damaged")
    } else if !entry.record.enabled {
        ui.dim("disabled")
    } else if !entry.pending_permissions().is_empty() {
        ui.warn_text("needs approval")
    } else {
        ui.good("enabled")
    }
}

fn list(app: &App) -> Result<()> {
    let ui = &app.ui;
    let entries = app.ctx.plugin_registry().list().map_err(CoreError::from)?;
    if ui.is_json() {
        return ui.json(&entries
            .iter()
            .map(|e| {
                json!({
                    "name": e.name,
                    "version": e.record.version,
                    "enabled": e.record.enabled,
                    "healthy": e.is_healthy(),
                    "source": e.record.source,
                    "commands": e.manifest.as_ref().map(|m| m.commands.iter().map(|c| c.name.clone()).collect::<Vec<_>>()),
                })
            })
            .collect::<Vec<_>>());
    }
    ui.header("Plugins");
    if entries.is_empty() {
        ui.note("No plugins installed. Create one with `jaspe create plugin <name>`.");
        return Ok(());
    }
    let rows: Vec<Vec<String>> = entries
        .iter()
        .map(|e| {
            vec![
                e.name.clone(),
                e.record.version.clone(),
                status_label(app, e),
                e.manifest
                    .as_ref()
                    .map(|m| {
                        m.commands
                            .iter()
                            .map(|c| c.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default(),
                ui.dim(&e.record.source),
            ]
        })
        .collect();
    ui.table(
        &["Plugin", "Version", "Status", "Commands", "Source"],
        &rows,
    );
    Ok(())
}

fn show_permissions(app: &App, capabilities: &Capabilities) {
    let ui = &app.ui;
    let lines = capabilities.describe();
    if lines.is_empty() {
        ui.line(format!(
            "  {}",
            ui.dim("none: the plugin runs fully sandboxed")
        ));
    } else {
        for line in lines {
            ui.line(format!("  {} {line}", ui.dim("•")));
        }
    }
}

fn install(app: &App, source: &str, force: bool, yes: bool) -> Result<()> {
    let ui = &app.ui;
    let registry = app.ctx.plugin_registry();
    let parsed = PluginSource::parse(source, app.cwd()).map_err(CoreError::from)?;
    let downloader = app.ctx.downloader()?;
    let spinner = ui.spinner(format!("Preparing {}", parsed.canonical()));
    let prepared = registry
        .prepare(&parsed, Some(&downloader), force)
        .map_err(CoreError::from)?;
    spinner.clear();

    let manifest = &prepared.manifest;
    if !ui.is_json() {
        ui.header("Plugin Installation");
        ui.kv(&[
            ("Plugin", ui.bold(manifest.name())),
            ("Version", manifest.plugin.version.clone()),
            ("Description", manifest.plugin.description.clone()),
            (
                "Commands",
                manifest
                    .commands
                    .iter()
                    .map(|c| c.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            ("Checksum", ui.dim(&prepared.sha256[..16])),
        ]);
        ui.blank();
        ui.section("Requested permissions");
        show_permissions(app, &manifest.capabilities);
        ui.blank();
    }

    let granted = if manifest.capabilities.is_empty() {
        Capabilities::default()
    } else if ui
        .confirm("Grant these permissions?", false, yes)
        .unwrap_or(false)
    {
        manifest.capabilities.clone()
    } else {
        Capabilities::default()
    };
    let approved = !manifest.capabilities.is_empty() && granted == manifest.capabilities;
    let report = registry
        .install(
            &prepared,
            InstallOptions {
                granted,
                force,
                enabled: true,
            },
        )
        .map_err(CoreError::from)?;

    if ui.is_json() {
        return ui.json(&json!({
            "name": report.name,
            "version": report.version,
            "previous": report.previous,
            "pending_permissions": report.pending_permissions,
        }));
    }
    ui.ok(format!(
        "Installed {} {}",
        ui.bold(&report.name),
        ui.dim(format!("v{}", report.version))
    ));
    if !report.pending_permissions.is_empty() && !approved {
        ui.warn("Some permissions were not granted; the plugin will run with fewer capabilities.");
        ui.hint(format!(
            "grant them later with `jaspe plugin grant {}`",
            report.name
        ));
    }
    Ok(())
}

fn remove(app: &App, name: &str) -> Result<()> {
    let entry = app
        .ctx
        .plugin_registry()
        .remove(name)
        .map_err(CoreError::from)?;
    app.ui.ok(format!("Removed {}", entry.name));
    Ok(())
}

fn update(app: &App, name: Option<String>, yes: bool) -> Result<()> {
    let ui = &app.ui;
    let registry = app.ctx.plugin_registry();
    let names: Vec<String> = match name {
        Some(name) => vec![name],
        None => registry
            .list()
            .map_err(CoreError::from)?
            .into_iter()
            .map(|e| e.name)
            .collect(),
    };
    if names.is_empty() {
        ui.note("No plugins installed.");
        return Ok(());
    }
    let downloader = app.ctx.downloader()?;
    for name in names {
        let spinner = ui.spinner(format!("Updating {name}"));
        let approve = |missing: &[String]| {
            spinner.message("Waiting for approval");
            ui.line(format!("{name} requests additional permissions:"));
            for line in missing {
                ui.line(format!("  {} {line}", ui.dim("•")));
            }
            ui.confirm("Grant them?", false, yes).unwrap_or(false)
        };
        let outcome = registry.update(&name, Some(&downloader), app.cwd(), &approve);
        spinner.clear();
        match outcome.map_err(CoreError::from)? {
            UpdateOutcome::Unchanged { version } => {
                ui.ok(format!("{name}: already up to date ({version})"))
            }
            UpdateOutcome::Updated {
                from,
                to,
                newly_granted,
            } => {
                ui.ok(format!("{name}: {from} → {to}"));
                if !newly_granted.is_empty() {
                    ui.note(format!("granted {} new permission(s)", newly_granted.len()));
                }
            }
        }
    }
    Ok(())
}

fn info(app: &App, name: &str) -> Result<()> {
    let ui = &app.ui;
    let entry = app
        .ctx
        .plugin_registry()
        .get(name)
        .map_err(CoreError::from)?;
    if ui.is_json() {
        return ui.json(&json!({"name": entry.name, "record": entry.record, "manifest": entry.manifest, "problem": entry.problem}));
    }
    ui.header("Plugin");
    let mut rows = vec![
        ("Name", ui.bold(&entry.name)),
        ("Version", entry.record.version.clone()),
        ("Status", status_label(app, &entry)),
        ("Source", entry.record.source.clone()),
        (
            "Installed",
            jaspe_utils::time::format_utc(entry.record.installed_at),
        ),
    ];
    if let Some(manifest) = &entry.manifest {
        rows.insert(2, ("Description", manifest.plugin.description.clone()));
        rows.push((
            "Compatible with",
            format!(
                "jaspe {} (protocol {})",
                manifest.compatibility.jaspe, manifest.compatibility.protocol
            ),
        ));
        rows.push((
            "Limits",
            format!(
                "{}s, {} MB memory, {} KB output",
                manifest.limits.timeout_secs,
                manifest.limits.memory_mb,
                manifest.limits.max_output_kb
            ),
        ));
    }
    ui.kv(&rows);
    if let Some(problem) = &entry.problem {
        ui.blank();
        ui.error(problem);
        return Ok(());
    }
    let Some(manifest) = &entry.manifest else {
        return Ok(());
    };
    if !manifest.commands.is_empty() {
        ui.blank();
        ui.section("Commands");
        let table: Vec<Vec<String>> = manifest
            .commands
            .iter()
            .map(|c| {
                vec![
                    c.name.clone(),
                    c.description.clone(),
                    ui.dim(c.usage.clone().unwrap_or_default()),
                ]
            })
            .collect();
        ui.table(&["Command", "Description", "Usage"], &table);
    }
    if !manifest.options.is_empty() {
        ui.blank();
        ui.section("Options (set under [plugins.<name>] in jaspe.toml)");
        let table: Vec<Vec<String>> = manifest
            .options
            .iter()
            .map(|o| {
                vec![
                    o.name.clone(),
                    format!("{:?}", o.kind).to_lowercase(),
                    o.default
                        .as_ref()
                        .map(|d| d.to_string())
                        .unwrap_or_default(),
                    if o.required {
                        "required".to_string()
                    } else {
                        String::new()
                    },
                    o.description.clone().unwrap_or_default(),
                ]
            })
            .collect();
        ui.table(&["Option", "Type", "Default", "", "Description"], &table);
    }
    ui.blank();
    ui.section("Permissions");
    let effective = entry.effective();
    show_permissions(app, &effective);
    let pending = entry.pending_permissions();
    if !pending.is_empty() {
        ui.blank();
        ui.warn("Requested but not granted:");
        ui.bullets(&pending);
        ui.hint(format!(
            "run `jaspe plugin grant {}` to allow them",
            entry.name
        ));
    }
    Ok(())
}

fn toggle(app: &App, name: &str, enabled: bool) -> Result<()> {
    app.ctx
        .plugin_registry()
        .set_enabled(name, enabled)
        .map_err(CoreError::from)?;
    app.ui.ok(format!(
        "{} {}",
        if enabled { "Enabled" } else { "Disabled" },
        name
    ));
    Ok(())
}

fn grant(app: &App, name: &str) -> Result<()> {
    let registry = app.ctx.plugin_registry();
    let entry = registry.get(name).map_err(CoreError::from)?;
    if let Some(manifest) = &entry.manifest {
        app.ui.section("Granting");
        show_permissions(app, &manifest.capabilities);
    }
    registry.grant_requested(name).map_err(CoreError::from)?;
    app.ui
        .ok(format!("{name} now has all the permissions it requests"));
    Ok(())
}

fn revoke(app: &App, name: &str) -> Result<()> {
    app.ctx
        .plugin_registry()
        .revoke_all(name)
        .map_err(CoreError::from)?;
    app.ui.ok(format!("Revoked every permission from {name}"));
    Ok(())
}

fn pack(app: &App, path: &std::path::Path, output: Option<std::path::PathBuf>) -> Result<()> {
    let ui = &app.ui;
    let root = app.absolute(path);
    let target = match output {
        Some(output) => app.absolute(&output),
        None => {
            let manifest = PluginManifest::load(&root).map_err(CoreError::from)?;
            root.join("dist").join(format!(
                "{}-{}.tar.gz",
                manifest.name(),
                manifest.plugin.version
            ))
        }
    };
    let report = pack_plugin(&root, &target).map_err(CoreError::from)?;
    if ui.is_json() {
        return ui.json(&json!({"name": report.name, "version": report.version, "archive": target, "sha256": report.sha256, "bytes": report.archive_bytes}));
    }
    ui.ok(format!(
        "Packed {} {} into {} ({})",
        ui.bold(&report.name),
        report.version,
        target.display(),
        format_bytes(report.archive_bytes)
    ));
    ui.kv(&[("SHA-256", report.sha256.clone())]);
    Ok(())
}

pub fn render_outcome(app: &App, outcome: &RunOutcome) {
    let ui = &app.ui;
    let response = &outcome.response;
    if let Some(message) = &response.message {
        ui.line(message);
    }
    for block in &response.blocks {
        match block {
            Block::Text { text } => ui.line(text),
            Block::Success { text } => ui.line(format!("{} {text}", ui.ok_mark())),
            Block::Warning { text } => ui.line(format!("{} {text}", ui.warn_mark())),
            Block::Table { headers, rows } => {
                let headers: Vec<&str> = headers.iter().map(String::as_str).collect();
                ui.table(&headers, rows);
            }
            Block::Keyvalue { title, items } => {
                if let Some(title) = title {
                    ui.section(title);
                }
                let rows: Vec<(&str, String)> = items
                    .iter()
                    .map(|i| (i.key.as_str(), i.value.clone()))
                    .collect();
                ui.kv(&rows);
            }
            Block::List { title, items } => {
                if let Some(title) = title {
                    ui.section(title);
                }
                ui.bullets(items);
            }
            Block::Json { value } => {
                ui.line(serde_json::to_string_pretty(value).unwrap_or_default())
            }
        }
    }
    for log in &outcome.logs {
        ui.debug(format!(
            "[{}] {}: {}",
            outcome.plugin, log.level, log.message
        ));
    }
    for note in &outcome.notes {
        ui.warn(note);
    }
    if ui.verbosity() > 0 {
        ui.debug(format!(
            "{} finished in {}",
            outcome.plugin,
            format_elapsed(outcome.duration)
        ));
    }
}

pub fn invoke(app: &App, plugin: &str, command: &str, args: Vec<String>) -> Result<()> {
    let ui = &app.ui;
    let context = run_context(&app.ctx, plugin, ui.is_interactive(), ui.color())?;
    let registry = app.ctx.plugin_registry();
    let host = PluginHost::new();
    let _ = jaspe_version();
    let outcome = registry
        .run(&host, plugin, command, args, &context)
        .map_err(CoreError::from)?;
    if ui.is_json() {
        return ui.json(&json!({
            "plugin": outcome.plugin,
            "message": outcome.response.message,
            "data": outcome.response.data,
            "blocks": outcome.response.blocks,
        }));
    }
    render_outcome(app, &outcome);
    Ok(())
}
