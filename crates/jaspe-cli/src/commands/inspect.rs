use anyhow::Result;
use jaspe_core::CoreError;
use jaspe_inspector::{InspectOptions, ProjectReport, Severity, inspect};

use crate::app::App;
use crate::cli::InspectArgs;

pub fn run(app: &App, args: InspectArgs) -> Result<()> {
    let ui = &app.ui;
    let dir = args
        .path
        .as_deref()
        .map(|p| app.absolute(p))
        .unwrap_or_else(|| app.cwd().to_path_buf());
    let report = inspect(
        &dir,
        &InspectOptions {
            check_tools: args.tools,
        },
    )
    .map_err(CoreError::from)?;
    if ui.is_json() {
        return ui.json(&report);
    }
    ui.header("Project Inspector");
    render(app, &report);
    Ok(())
}

fn render(app: &App, report: &ProjectReport) {
    let ui = &app.ui;
    let mut rows = vec![
        ("Project", ui.bold(&report.name)),
        ("Framework", report.kind_label()),
    ];
    if let Some(runtime) = &report.runtime {
        let text = match report.runtime_version.as_deref() {
            Some(version) => format!("{runtime} {}", ui.dim(version)),
            None => runtime.to_string(),
        };
        rows.push(("Runtime", text));
    }
    if let Some(manager) = report.package_manager {
        rows.push(("Package manager", manager.label().to_string()));
    }
    if let Some(language) = &report.language {
        rows.push(("Language", language.clone()));
    }
    if !report.tools.is_empty() {
        rows.push(("Tooling", report.tools.join(", ")));
    }
    rows.push((
        "Git",
        match (&report.git.initialized, &report.git.branch) {
            (true, Some(branch)) => format!("branch {branch}"),
            (true, None) => "repository (no commits yet)".to_string(),
            (false, _) => ui.dim("not a repository"),
        },
    ));
    if let Some(docker) = &report.docker {
        let mut parts = Vec::new();
        parts.extend(docker.dockerfiles.iter().cloned());
        parts.extend(docker.compose_files.iter().cloned());
        rows.push(("Docker", parts.join(", ")));
    }
    rows.push((
        "Jaspe config",
        if report.has_jaspe_config {
            "jaspe.toml".to_string()
        } else {
            ui.dim("missing (run `jaspe init`)")
        },
    ));
    ui.kv(&rows);

    if let Some(monorepo) = &report.monorepo {
        ui.blank();
        ui.section(&format!("Monorepo ({})", monorepo.tools.join(", ")));
        let table: Vec<Vec<String>> = monorepo
            .members
            .iter()
            .map(|m| {
                vec![
                    m.name.clone(),
                    m.path.clone(),
                    m.ecosystem.label().to_string(),
                ]
            })
            .collect();
        ui.table(&["Package", "Path", "Type"], &table);
    }

    let commands = &report.commands;
    let command_rows: Vec<(&str, String)> = [
        ("Install", &commands.install),
        ("Dev", &commands.dev),
        ("Build", &commands.build),
        ("Test", &commands.test),
        ("Lint", &commands.lint),
    ]
    .into_iter()
    .filter_map(|(label, value)| value.as_ref().map(|v| (label, v.clone())))
    .collect();
    if !command_rows.is_empty() {
        ui.blank();
        ui.section("Commands");
        ui.kv_indented(&command_rows, 2);
    }

    ui.blank();
    if report.issues.is_empty() {
        ui.line(format!("{} {}", ui.ok_mark(), "No problems found"));
    } else {
        ui.section("Findings");
        for issue in &report.issues {
            let mark = match issue.severity {
                Severity::Error => ui.fail_mark(),
                Severity::Warning => ui.warn_mark(),
                Severity::Info => ui.dim("i"),
            };
            ui.line(format!("  {mark} {}", issue.message));
            if let Some(hint) = &issue.hint {
                ui.line(format!("      {}", ui.dim(hint)));
            }
        }
    }
    if !report.recommendations.is_empty() {
        ui.blank();
        ui.section("Recommendations");
        for item in &report.recommendations {
            match &item.command {
                Some(command) => ui.line(format!(
                    "  › {}  {}",
                    item.message,
                    ui.dim(format!("$ {command}"))
                )),
                None => ui.line(format!("  › {}", item.message)),
            }
        }
    }
}
