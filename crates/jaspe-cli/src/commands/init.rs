use anyhow::Result;
use jaspe_core::init::{InitRequest, init};
use serde_json::json;

use crate::app::App;
use crate::cli::InitArgs;

pub fn run(app: &App, args: InitArgs) -> Result<()> {
    let ui = &app.ui;
    let dir = args
        .path
        .as_deref()
        .map(|p| app.absolute(p))
        .unwrap_or_else(|| app.cwd().to_path_buf());
    let report = init(&InitRequest {
        dir,
        name: args.name,
        force: args.force,
        dry_run: args.dry_run,
    })?;
    if ui.is_json() {
        return ui.json(&json!({
            "file": report.file,
            "written": report.written,
            "detected": report.detected,
            "tasks": report.tasks,
            "config": report.toml,
        }));
    }
    ui.header("Project Initialisation");
    ui.kv(&[
        ("Project", ui.bold(&report.config.project.name)),
        ("Detected", report.detected.clone()),
        (
            "Tasks",
            if report.tasks.is_empty() {
                ui.dim("none detected")
            } else {
                report.tasks.join(", ")
            },
        ),
    ]);
    ui.blank();
    if report.written {
        ui.ok(format!("Created {}", report.file.display()));
        ui.hint("review it, then try `jaspe inspect`, `jaspe dev` or `jaspe run`");
    } else {
        ui.line(ui.dim("jaspe.toml (dry run, nothing written):"));
        ui.print(&report.toml);
    }
    Ok(())
}
