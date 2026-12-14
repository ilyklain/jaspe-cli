use anyhow::Result;
use jaspe_core::deploy::{execute, plan};
use jaspe_core::lifecycle::{Lifecycle, execute as run_lifecycle, plan as lifecycle_plan};
use jaspe_utils::time::format_elapsed;
use jaspe_utils::units::format_bytes;
use serde_json::json;

use crate::app::{App, TaskPrinter};
use crate::cli::DeployArgs;

pub fn run(app: &App, args: DeployArgs) -> Result<()> {
    let ui = &app.ui;
    let handle = app.project()?;
    let plan = plan(&handle, args.target.as_deref())?;

    if !ui.is_json() {
        ui.header("Deploy");
        let mut rows = vec![
            ("Project", ui.bold(&handle.config.project.name)),
            ("Target", plan.name.clone()),
            ("Provider", plan.target.provider.clone()),
        ];
        if let Some(source) = &plan.source {
            rows.push((
                "Source",
                jaspe_utils::fs::display_relative(source, &handle.root),
            ));
        }
        ui.kv(&rows);
        ui.blank();
        ui.section("Steps");
        let mut steps = Vec::new();
        if plan.build_first && !args.no_build {
            steps.push("build the project first".to_string());
        }
        steps.extend(plan.steps.iter().cloned());
        ui.bullets(&steps);
        ui.blank();
    }

    if args.dry_run {
        let report = execute(&handle, &plan, app.shell(), true)?;
        if ui.is_json() {
            return ui.json(&json!({"dry_run": true, "target": plan.name, "steps": report.steps}));
        }
        ui.note("dry run: nothing was changed");
        return Ok(());
    }

    if !ui.confirm(&format!("Deploy to `{}`?", plan.name), false, args.yes)? {
        ui.note("cancelled, nothing was deployed");
        return Ok(());
    }

    if plan.build_first && !args.no_build {
        let build = lifecycle_plan(&handle, Lifecycle::Build)?;
        let options = app.run_options(&handle, None)?;
        let mut printer = TaskPrinter {
            ui,
            quiet_tasks: ui.is_json(),
        };
        run_lifecycle(&handle, &build, &options, &mut printer)?;
    }

    let spinner = ui.spinner(format!("Deploying to {}", plan.name));
    let report = execute(&handle, &plan, app.shell(), false)?;
    spinner.clear();

    if ui.is_json() {
        return ui.json(&json!({
            "target": report.target,
            "provider": report.provider,
            "files": report.files,
            "bytes": report.bytes,
            "backup": report.backup,
            "artifact": report.artifact,
            "seconds": report.seconds,
        }));
    }
    ui.ok(format!(
        "Deployed to {} in {}",
        ui.bold(&report.target),
        format_elapsed(std::time::Duration::from_secs_f64(report.seconds))
    ));
    let mut rows = Vec::new();
    if report.files > 0 {
        rows.push((
            "Content",
            format!("{} files, {}", report.files, format_bytes(report.bytes)),
        ));
    }
    if let Some(artifact) = &report.artifact {
        rows.push(("Artifact", artifact.display().to_string()));
    }
    if let Some(backup) = &report.backup {
        rows.push(("Backup", backup.display().to_string()));
    }
    if !rows.is_empty() {
        ui.kv(&rows);
    }
    Ok(())
}
